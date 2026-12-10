#!/usr/bin/env python3
"""Scan release artifacts with VirusTotal API v3 and enforce policy checks."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import http.client
import json
import os
import pathlib
import sys
import time
import urllib.error
import urllib.request
import uuid

VT_API_BASE = "https://www.virustotal.com/api/v3"
DIRECT_UPLOAD_LIMIT = 32 * 1024 * 1024
MAX_ANALYSIS_WAIT_SECS = 20 * 60
DEFAULT_REQUEST_GAP_SECS = 16.0
DEFAULT_POLL_INTERVAL_SECS = 20.0
MAX_REPORT_RETRIES = 6
PRIORITY_ENGINES = ("Bitdefender", "Kaspersky")


@dataclass
class PendingAnalysis:
    artifact: pathlib.Path
    file_hash: str
    analysis_id: str
    uploaded_at: float
    deadline: float
    next_poll_at: float
    analysis_completed: bool = False
    report_attempts: int = 0


def _configure_line_buffering() -> None:
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            reconfigure(line_buffering=True)


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


class RateLimiter:
    """Space API calls to respect VirusTotal free-tier limits."""

    def __init__(self, min_interval_secs: float = DEFAULT_REQUEST_GAP_SECS) -> None:
        self.min_interval_secs = min_interval_secs
        self._last_call = 0.0

    def wait(self) -> None:
        if self.min_interval_secs <= 0:
            return
        elapsed = time.monotonic() - self._last_call
        if self._last_call > 0 and elapsed < self.min_interval_secs:
            time.sleep(self.min_interval_secs - elapsed)
        self._last_call = time.monotonic()


def vt_request(
    method: str,
    url: str,
    api_key: str,
    limiter: RateLimiter,
    data: bytes | None = None,
    headers: dict[str, str] | None = None,
    timeout: int = 120,
) -> tuple[int, dict]:
    """Perform an HTTP request with retry handling for 429 and transient 5xx."""
    req_headers = {"x-apikey": api_key, "Accept": "application/json"}
    if headers:
        req_headers.update(headers)

    for attempt in range(6):
        limiter.wait()
        req = urllib.request.Request(url, data=data, headers=req_headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                raw = resp.read().decode("utf-8", errors="replace")
                return resp.status, json.loads(raw) if raw else {}
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8", errors="replace")
            if err.code == 404:
                return 404, {}
            if err.code in (429, 500, 502, 503, 504) and attempt < 5:
                wait_secs = 65 if err.code == 429 else 10 * (attempt + 1)
                print(
                    f"[vt] HTTP {err.code} on {url}; retrying in {wait_secs}s",
                    file=sys.stderr,
                )
                time.sleep(wait_secs)
                continue
            raise RuntimeError(f"VirusTotal HTTP {err.code} on {url}: {raw}") from err
        except (urllib.error.URLError, http.client.HTTPException, TimeoutError) as err:
            if attempt < 5:
                wait_secs = 10 * (attempt + 1)
                print(
                    f"[vt] Network error ({err}); retrying in {wait_secs}s",
                    file=sys.stderr,
                )
                time.sleep(wait_secs)
                continue
            raise RuntimeError(f"VirusTotal request failed on {url}: {err}") from err
    raise RuntimeError(f"VirusTotal request exhausted retries on {url}")


def upload_multipart(
    upload_url: str,
    file_path: pathlib.Path,
    api_key: str,
    limiter: RateLimiter,
) -> str:
    """Upload a file as multipart/form-data and return the analysis id."""
    boundary = f"----BricksVTBoundary{uuid.uuid4().hex}"
    filename = file_path.name.replace('"', "")
    prefix = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{filename}"\r\n'
        f"Content-Type: application/octet-stream\r\n\r\n"
    ).encode("utf-8")
    suffix = f"\r\n--{boundary}--\r\n".encode("utf-8")
    total_size = len(prefix) + file_path.stat().st_size + len(suffix)

    parsed = urllib.request.urlparse(upload_url)
    if parsed.scheme != "https":
        raise ValueError(f"Refusing non-HTTPS upload URL: {upload_url}")

    for attempt in range(4):
        limiter.wait()
        conn = http.client.HTTPSConnection(parsed.netloc, timeout=600)
        try:
            target = parsed.path + (f"?{parsed.query}" if parsed.query else "")
            conn.putrequest("POST", target)
            conn.putheader("x-apikey", api_key)
            conn.putheader("Accept", "application/json")
            conn.putheader("Content-Type", f"multipart/form-data; boundary={boundary}")
            conn.putheader("Content-Length", str(total_size))
            conn.endheaders()
            conn.send(prefix)
            with file_path.open("rb") as handle:
                while True:
                    chunk = handle.read(4 * 1024 * 1024)
                    if not chunk:
                        break
                    conn.send(chunk)
            conn.send(suffix)
            resp = conn.getresponse()
            raw = resp.read().decode("utf-8", errors="replace")
            if resp.status == 429 and attempt < 3:
                print("[vt] HTTP 429 during upload; waiting 65s", file=sys.stderr)
                time.sleep(65)
                continue
            if resp.status >= 500 and attempt < 3:
                wait_secs = 10 * (attempt + 1)
                print(
                    f"[vt] Upload HTTP {resp.status} for {file_path.name}; retrying in {wait_secs}s",
                    file=sys.stderr,
                )
                time.sleep(wait_secs)
                continue
            if resp.status >= 400:
                raise RuntimeError(f"Upload failed ({resp.status}): {raw}")
            payload = json.loads(raw)
            return payload["data"]["id"]
        except (OSError, http.client.HTTPException, TimeoutError) as err:
            if attempt < 3:
                wait_secs = 10 * (attempt + 1)
                print(
                    f"[vt] Upload network error for {file_path.name} ({err}); retrying in {wait_secs}s",
                    file=sys.stderr,
                )
                time.sleep(wait_secs)
                continue
            raise RuntimeError(f"Upload failed for {file_path.name}: {err}") from err
        finally:
            conn.close()
    raise RuntimeError(f"Upload exhausted retries for {file_path.name}")


def _upload_for_scan(
    file_path: pathlib.Path,
    api_key: str,
    limiter: RateLimiter,
) -> str:
    """Resolve upload endpoint, upload an artifact, and return its analysis id."""
    size = file_path.stat().st_size
    size_mib = size / (1024 * 1024)
    print(f"[vt] Uploading {file_path.name} ({size_mib:.1f} MiB)...")
    if size <= DIRECT_UPLOAD_LIMIT:
        upload_url = f"{VT_API_BASE}/files"
    else:
        _, url_payload = vt_request(
            "GET", f"{VT_API_BASE}/files/upload_url", api_key, limiter
        )
        upload_url = url_payload["data"]

    started = time.monotonic()
    analysis_id = upload_multipart(upload_url, file_path, api_key, limiter)
    elapsed = time.monotonic() - started
    print(f"[vt] Uploaded {file_path.name} in {elapsed:.1f}s (analysis={analysis_id})")
    return analysis_id


def evaluate_file_report(payload: dict, max_malicious: int = 5) -> dict:
    """Evaluate VirusTotal file report against release security policy."""
    attrs = payload.get("data", {}).get("attributes", {})
    stats = attrs.get("last_analysis_stats", {})
    results = attrs.get("last_analysis_results", {})

    malicious = int(stats.get("malicious", 0))
    total = sum(
        int(stats.get(k, 0))
        for k in ("malicious", "suspicious", "undetected", "harmless")
    )

    flagged_priority: list[str] = []
    for engine in PRIORITY_ENGINES:
        category = results.get(engine, {}).get("category", "undetected")
        if category in ("malicious", "suspicious"):
            flagged_priority.append(f"{engine}:{category}")

    reasons: list[str] = []
    if total == 0:
        reasons.append("empty VirusTotal analysis stats")
    if malicious >= max_malicious:
        reasons.append(f"malicious={malicious} >= {max_malicious}")
    if flagged_priority:
        reasons.append("priority engine detection (" + ", ".join(flagged_priority) + ")")

    return {
        "malicious": malicious,
        "total": total,
        "flagged_priority": flagged_priority,
        "passed": len(reasons) == 0,
        "reasons": reasons,
    }


def _has_stats(report: dict) -> bool:
    stats = report.get("data", {}).get("attributes", {}).get("last_analysis_stats", {})
    return sum(int(stats.get(k, 0)) for k in ("malicious", "suspicious", "undetected", "harmless")) > 0


def _build_verdict(
    file_path: pathlib.Path,
    file_hash: str,
    report: dict,
    max_malicious: int,
) -> dict:
    verdict = evaluate_file_report(report, max_malicious=max_malicious)
    verdict["name"] = file_path.name
    verdict["sha256"] = file_hash
    verdict["url"] = f"https://www.virustotal.com/gui/file/{file_hash}"
    return verdict


def scan_artifacts(
    files: list[pathlib.Path],
    api_key: str,
    limiter: RateLimiter,
    max_malicious: int,
    analysis_wait_secs: float = MAX_ANALYSIS_WAIT_SECS,
    poll_interval_secs: float = DEFAULT_POLL_INTERVAL_SECS,
) -> list[dict]:
    """Scan all artifacts using upfront hash lookups, batched uploads, and round-robin polling."""
    verdicts_by_name: dict[str, dict] = {}
    to_upload: list[tuple[pathlib.Path, str]] = []

    total_files = len(files)
    for idx, artifact in enumerate(files, start=1):
        file_hash = sha256_file(artifact)
        print(f"[vt] [{idx}/{total_files}] Checking existing report for {artifact.name} ({file_hash[:12]}...)")
        status, report = vt_request(
            "GET", f"{VT_API_BASE}/files/{file_hash}", api_key, limiter
        )
        if status != 404 and _has_stats(report):
            verdict = _build_verdict(artifact, file_hash, report, max_malicious)
            verdicts_by_name[artifact.name] = verdict
            print(
                f"[vt] [{idx}/{total_files}] Cache hit {artifact.name}: "
                f"passed={verdict['passed']} ({verdict['malicious']}/{verdict['total']})"
            )
        else:
            to_upload.append((artifact, file_hash))

    pending: list[PendingAnalysis] = []
    for artifact, file_hash in to_upload:
        analysis_id = _upload_for_scan(artifact, api_key, limiter)
        uploaded_at = time.monotonic()
        pending.append(
            PendingAnalysis(
                artifact=artifact,
                file_hash=file_hash,
                analysis_id=analysis_id,
                uploaded_at=uploaded_at,
                deadline=uploaded_at + analysis_wait_secs,
                next_poll_at=uploaded_at + poll_interval_secs,
            )
        )

    while pending:
        next_idx = min(range(len(pending)), key=lambda i: pending[i].next_poll_at)
        item = pending.pop(next_idx)

        now = time.monotonic()
        target_time = min(item.next_poll_at, item.deadline)
        if now < target_time:
            time.sleep(target_time - now)

        now = time.monotonic()
        if now >= item.deadline:
            raise TimeoutError(
                f"Timed out waiting for VirusTotal analysis of {item.artifact.name}"
            )

        if not item.analysis_completed:
            _, payload = vt_request(
                "GET", f"{VT_API_BASE}/analyses/{item.analysis_id}", api_key, limiter
            )
            analysis_status = payload.get("data", {}).get("attributes", {}).get("status")
            if analysis_status != "completed":
                elapsed = int(time.monotonic() - item.uploaded_at)
                print(
                    f"[vt] {item.artifact.name}: status={analysis_status or 'unknown'} "
                    f"({elapsed}s elapsed, {len(pending) + 1} pending)"
                )
                item.next_poll_at = time.monotonic() + poll_interval_secs
                pending.append(item)
                continue

            item.analysis_completed = True
            elapsed = int(time.monotonic() - item.uploaded_at)
            print(f"[vt] Analysis completed for {item.artifact.name} in {elapsed}s; fetching report...")

        status, report = vt_request(
            "GET", f"{VT_API_BASE}/files/{item.file_hash}", api_key, limiter
        )
        if status != 404 and _has_stats(report):
            verdicts_by_name[item.artifact.name] = _build_verdict(
                item.artifact, item.file_hash, report, max_malicious
            )
        else:
            item.report_attempts += 1
            if item.report_attempts >= MAX_REPORT_RETRIES:
                raise RuntimeError(
                    f"File report unavailable after scan for {item.artifact.name}"
                )
            item.next_poll_at = time.monotonic() + poll_interval_secs
            pending.append(item)

    return [verdicts_by_name[artifact.name] for artifact in files]


def scan_artifact(
    file_path: pathlib.Path,
    api_key: str,
    limiter: RateLimiter,
    max_malicious: int,
) -> dict:
    return scan_artifacts([file_path], api_key, limiter, max_malicious)[0]


def main(argv: list[str]) -> int:
    _configure_line_buffering()

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dir", type=pathlib.Path, help="Directory of release artifacts")
    parser.add_argument(
        "--summary-out",
        type=pathlib.Path,
        required=True,
        help="Path to write Markdown summary lines",
    )
    parser.add_argument("--max-malicious", type=int, default=5)
    args = parser.parse_args(argv)

    api_key = os.environ.get("VT_API_KEY", "").strip()
    if not api_key:
        print("Error: VT_API_KEY environment variable is empty or missing.", file=sys.stderr)
        return 2

    files = sorted(
        p for p in args.dir.iterdir()
        if p.is_file() and p.name != "SHA256SUMS.txt" and not p.name.endswith(".sig")
    )
    if not files:
        print(f"Error: no artifacts found in {args.dir}", file=sys.stderr)
        return 2

    limiter = RateLimiter()
    verdicts = scan_artifacts(files, api_key, limiter, args.max_malicious)
    failed = False
    for verdict in verdicts:
        print(f"[vt] {verdict['name']}: passed={verdict['passed']} ({verdict['malicious']}/{verdict['total']})")
        if not verdict["passed"]:
            failed = True
            print(
                f"[vt] BLOCKED {verdict['name']}: {'; '.join(verdict['reasons'])}",
                file=sys.stderr,
            )

    summary_lines = [
        f"  - `{v['name']}`: `{v['malicious']}/{v['total']}` ([Report]({v['url']}))"
        for v in verdicts
    ]
    args.summary_out.parent.mkdir(parents=True, exist_ok=True)
    args.summary_out.write_text("\n".join(summary_lines) + "\n", encoding="utf-8")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
