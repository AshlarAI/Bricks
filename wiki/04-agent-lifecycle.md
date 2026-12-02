# Agent Lifecycle

This page is a summary. The full reference is [Agent API](/docs/api-agent) on the documentation site.

- The agent sends the conversation and tool definitions to the provider. If the model returns tool calls, the agent runs them and sends the results back, repeating until the model finishes its turn.
- The loop stops when the model ends its turn, when the run is cancelled, when an error occurs, or when the no-progress guard fires. There is no fixed turn limit.
- `Agent::run` returns an `AgentOutput` containing the final message, token usage, stop reason, turn count, and tool call records.
- `Agent::run_stream` returns an `AgentStream` of `AgentEvent` values. Call `AgentStream::collect` to wait for the final `AgentOutput`.
- Auto-compaction (`auto_compact(true)`) shortens the conversation when the context window fills up. Setting `session_id` and `memory(...)` on `AgentBuilder` saves and reloads session history across runs.
- The `Agent` tool starts sub-agents in the background. Their reports reach the parent between turns, and they stream live text and thinking deltas (`SubAgentEvent::TextDelta`, `SubAgentEvent::ThinkingDelta`) plus stream retries (`SubAgentEvent::StreamRetry`) while running. `Managent` waits for them, reads their results, and inspects, applies, or discards the changes of worktree sub-agents.

## Streaming Timeouts, Retries, and Interrupted Responses

- **Timeouts:** By default, the agent waits up to `90s` (`response_timeout`) for a provider to begin responding and up to `240s` (`stream_idle_timeout`) between incoming stream chunks.
- **Stream errors:** Network drops, idle timeouts, server errors, rate limits, and protocol issues are classified with `StreamErrorKind` and reported as `BricksError::StreamInterrupted`.
- **Mid-stream retries:** If a stream fails before any tool has executed, the agent automatically retries from the start of that turn (up to 5 recoveries) and emits `AgentEvent::StreamRetry`.
- **Partial response persistence:** When an interrupted turn cannot be recovered (for example after partial output or tool work), the partial assistant response is kept in conversation history with `MessageMetadata::interrupted` set to `true`.
- **Tool progress:** Long-running tools (such as `Bash` and MCP calls) report progress through `ProgressSink`, which retains the latest progress message for observers.
