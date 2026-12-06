//! Verify that tool-result budget eviction invalidates `ReadFileState` only
//! for the `Read` file paths whose results were evicted, leaving non-evicted
//! reads memoized across turns.

use bricks_agent::Agent;
use bricks_agent::control::scripted::{Reply, Script, ScriptedProvider};
use bricks_types::{ContentBlock, MessageContent, ToolResultContent};
use serde_json::json;
use std::collections::HashMap;
use tempfile::tempdir;

#[tokio::test]
async fn tool_result_eviction_invalidates_only_evicted_read_paths() {
    let dir = tempdir().unwrap();
    let big = dir.path().join("big.txt");
    let recent = dir.path().join("recent.txt");
    let big_body = format!("BIG_MARKER {}\n", "a".repeat(500));
    let recent_body = format!("RECENT_MARKER {}\n", "b".repeat(500));
    std::fs::write(&big, &big_body).unwrap();
    std::fs::write(&recent, &recent_body).unwrap();

    let script = Script::new(vec![
        Reply::tool("r_big", "Read", json!({"file_path": "big.txt"})),
        Reply::tool("r_recent", "Read", json!({"file_path": "recent.txt"})),
        Reply::text("read both"),
        Reply::text("pad"),
        Reply::tool("r_recent_again", "Read", json!({"file_path": "recent.txt"})),
        Reply::tool("r_big_again", "Read", json!({"file_path": "big.txt"})),
        Reply::text("done"),
    ]);
    let agent = Agent::builder()
        .provider(ScriptedProvider::new("test/a", script))
        .model("test/a")
        .tools(bricks_tools::filesystem())
        .working_dir(dir.path())
        .tool_result_budget(400)
        .build()
        .unwrap();

    agent.run("step 1").await.unwrap();
    agent.run("step 2").await.unwrap();
    agent.run("step 3").await.unwrap();

    let msgs = agent.messages();
    let mut by_id = HashMap::new();
    for m in &msgs {
        if let MessageContent::Blocks(bs) = &m.content {
            for b in bs {
                if let ContentBlock::ToolResult {
                    tool_use_id,
                    content: ToolResultContent::Text(t),
                    ..
                } = b
                {
                    by_id.insert(tool_use_id.clone(), t.clone());
                }
            }
        }
    }
    assert!(
        by_id["r_big"].starts_with("[tool result removed"),
        "expected r_big to be evicted, got: {}",
        by_id["r_big"]
    );
    assert!(
        by_id["r_recent_again"].contains("[file_unchanged]"),
        "non-evicted recent.txt should stay memoized, got: {}",
        by_id["r_recent_again"]
    );
    assert!(
        by_id["r_big_again"].contains("BIG_MARKER")
            && !by_id["r_big_again"].contains("[file_unchanged]"),
        "evicted big.txt should have been invalidated and re-read in full, got: {}",
        by_id["r_big_again"]
    );
}
