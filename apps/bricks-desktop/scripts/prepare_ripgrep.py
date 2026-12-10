#!/usr/bin/env python3
"""Download, verify, and stage ripgrep binaries and license notices for Tauri bundling."""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import pathlib
import platform
import shutil
import stat
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from dataclasses import dataclass

RIPGREP_VERSION = "16.0.0"
RELEASE_BASE_URL = f"https://github.com/BurntSushi/ripgrep/releases/download/{RIPGREP_VERSION}"
LICENSE_FILES = (
    "COPYING",
    "LICENSE-MIT",
    "UNLICENSE",
)


@dataclass(frozen=True)
class RipgrepAsset:
    platform: str
    filename: str
    sha256: str
    archive_type: str
    binary_name: str


ASSETS: dict[str, RipgrepAsset] = {
    "macos-arm64": RipgrepAsset(
        platform="macos-arm64",
        filename=f"ripgrep-{RIPGREP_VERSION}-aarch64-apple-darwin.tar.gz",
        sha256="5a145656d5067144001bfce6648767fd3254599aa736f1ffdb7fb907760b8ca1",
        archive_type="tar.gz",
        binary_name="rg",
    ),
    "windows-x64": RipgrepAsset(
        platform="windows-x64",
        filename=f"ripgrep-{RIPGREP_VERSION}-x86_64-pc-windows-msvc.zip",
        sha256="f418ae83e63046a94a7b5f3a44bf3a169f66e689164856ecee02547131c73931",
        archive_type="zip",
        binary_name="rg.exe",
    ),
}


def detect_platform() -> str:
    sys_name = sys.platform
    machine = platform.machine().lower()
    if sys_name == "darwin" and machine in ("arm64", "aarch64"):
        return "macos-arm64"
    if sys_name == "win32" and machine in ("amd64", "x86_64"):
        return "windows-x64"
    raise RuntimeError(f"Unsupported host platform for ripgrep bundling: {sys_name}/{machine}")


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_sha256(path: pathlib.Path, expected_sha256: str) -> None:
    actual = sha256_file(path)
    if actual.lower() != expected_sha256.lower():
        raise ValueError(
            f"SHA-256 mismatch for {path.name}: expected {expected_sha256}, got {actual}"
        )


def _download_file(url: str, dest: pathlib.Path) -> None:
    req = urllib.request.Request(url, headers={"User-Agent": "bricks-desktop-build"})
    with urllib.request.urlopen(req, timeout=120) as resp, dest.open("wb") as out:
        shutil.copyfileobj(resp, out)


def _validate_archive_member_path(raw_name: str, *, allow_backslash: bool) -> tuple[str, ...]:
    if not raw_name or raw_name.startswith(("/", "\\")):
        raise ValueError(f"Unsafe archive member path: {raw_name}")
    if not allow_backslash and "\\" in raw_name:
        raise ValueError(f"Unsafe archive member path: {raw_name}")
    normalized = raw_name.replace("\\", "/") if allow_backslash else raw_name
    parts = tuple(part for part in normalized.split("/") if part)
    if not parts or any(part in ("", ".", "..") for part in parts):
        raise ValueError(f"Unsafe archive member path: {raw_name}")
    if ":" in parts[0]:
        raise ValueError(f"Unsafe archive member path: {raw_name}")
    return parts


def _stage_extracted_files(
    *,
    out_dir: pathlib.Path,
    staging_dir: pathlib.Path,
    asset: RipgrepAsset,
    extracted_names: set[str],
) -> None:
    expected = {asset.binary_name, *LICENSE_FILES}
    missing = sorted(expected - extracted_names)
    if missing:
        shutil.rmtree(staging_dir, ignore_errors=True)
        raise FileNotFoundError(
            f"Missing expected ripgrep files in archive: {', '.join(missing)}"
        )

    bin_dest = staging_dir / "bin" / asset.binary_name
    if not bin_dest.is_file():
        shutil.rmtree(staging_dir, ignore_errors=True)
        raise FileNotFoundError(f"ripgrep binary missing after extraction: {bin_dest}")
    if asset.platform == "macos-arm64":
        os.chmod(bin_dest, 0o755)

    for license_name in LICENSE_FILES:
        lic_dest = staging_dir / "licenses" / license_name
        if not lic_dest.is_file():
            shutil.rmtree(staging_dir, ignore_errors=True)
            raise FileNotFoundError(f"ripgrep license notice missing after extraction: {lic_dest}")
        os.chmod(lic_dest, 0o644)

    for folder in ("bin", "licenses"):
        target = out_dir / folder
        if target.exists():
            shutil.rmtree(target)
        (staging_dir / folder).rename(target)
    shutil.rmtree(staging_dir, ignore_errors=True)


def extract_macos_tarball(
    archive_path: pathlib.Path,
    out_dir: pathlib.Path,
    asset: RipgrepAsset | None = None,
) -> pathlib.Path:
    asset = asset or ASSETS["macos-arm64"]
    out_dir.mkdir(parents=True, exist_ok=True)
    staging_dir = out_dir / ".staging-ripgrep"
    if staging_dir.exists():
        shutil.rmtree(staging_dir)
    (staging_dir / "bin").mkdir(parents=True, exist_ok=True)
    (staging_dir / "licenses").mkdir(parents=True, exist_ok=True)

    wanted = {asset.binary_name, *LICENSE_FILES}
    extracted: set[str] = set()

    try:
        with tarfile.open(archive_path, "r:gz") as tar:
            for member in tar.getmembers():
                if member.issym() or member.islnk():
                    raise ValueError(f"Unexpected link in ripgrep archive: {member.name}")
                raw = member.name.removeprefix("./")
                if raw in ("", "."):
                    continue
                parts = _validate_archive_member_path(raw, allow_backslash=False)
                if member.isdir():
                    continue
                if not member.isfile():
                    raise ValueError(f"Unexpected archive entry type in ripgrep archive: {member.name}")
                # Accept either `<top-dir>/<file>` or `<file>`.
                if len(parts) > 2 or parts[-1] not in wanted:
                    continue
                name = parts[-1]
                dest = (
                    staging_dir / "bin" / name
                    if name == asset.binary_name
                    else staging_dir / "licenses" / name
                )
                src = tar.extractfile(member)
                if src is None:
                    raise ValueError(f"Could not read archive member: {member.name}")
                with src, dest.open("wb") as out:
                    shutil.copyfileobj(src, out)
                extracted.add(name)
    except Exception:
        shutil.rmtree(staging_dir, ignore_errors=True)
        raise

    _stage_extracted_files(
        out_dir=out_dir,
        staging_dir=staging_dir,
        asset=asset,
        extracted_names=extracted,
    )
    return out_dir / "bin" / asset.binary_name


def extract_windows_zip(
    archive_path: pathlib.Path,
    out_dir: pathlib.Path,
    asset: RipgrepAsset | None = None,
) -> pathlib.Path:
    asset = asset or ASSETS["windows-x64"]
    out_dir.mkdir(parents=True, exist_ok=True)
    staging_dir = out_dir / ".staging-ripgrep"
    if staging_dir.exists():
        shutil.rmtree(staging_dir)
    (staging_dir / "bin").mkdir(parents=True, exist_ok=True)
    (staging_dir / "licenses").mkdir(parents=True, exist_ok=True)

    wanted = {asset.binary_name, *LICENSE_FILES}
    extracted: set[str] = set()

    try:
        with zipfile.ZipFile(archive_path, "r") as zf:
            for info in zf.infolist():
                if stat.S_ISLNK(info.external_attr >> 16):
                    raise ValueError(f"Unexpected symlink in ripgrep archive: {info.filename}")
                if info.is_dir():
                    continue
                parts = _validate_archive_member_path(info.filename, allow_backslash=True)
                # Accept either `<top-dir>/<file>` or `<file>`.
                if len(parts) > 2 or parts[-1] not in wanted:
                    continue
                name = parts[-1]
                dest = (
                    staging_dir / "bin" / name
                    if name == asset.binary_name
                    else staging_dir / "licenses" / name
                )
                with zf.open(info, "r") as src, dest.open("wb") as out:
                    shutil.copyfileobj(src, out)
                extracted.add(name)
    except Exception:
        shutil.rmtree(staging_dir, ignore_errors=True)
        raise

    _stage_extracted_files(
        out_dir=out_dir,
        staging_dir=staging_dir,
        asset=asset,
        extracted_names=extracted,
    )
    return out_dir / "bin" / asset.binary_name


def _is_cached(asset: RipgrepAsset, out_dir: pathlib.Path) -> bool:
    stamp_path = out_dir / ".ripgrep-stamp.json"
    if not stamp_path.is_file():
        return False
    try:
        stamp = json.loads(stamp_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return False
    if (
        stamp.get("version") != RIPGREP_VERSION
        or stamp.get("platform") != asset.platform
        or stamp.get("sha256") != asset.sha256
    ):
        return False

    bin_path = out_dir / "bin" / asset.binary_name
    if not bin_path.is_file():
        return False
    if asset.platform == "macos-arm64" and not os.access(bin_path, os.X_OK):
        return False
    return all((out_dir / "licenses" / name).is_file() for name in LICENSE_FILES)


def build_tauri_config(
    *,
    platform_name: str,
    out_dir: pathlib.Path,
    app_version: str | None = None,
    create_updater_artifacts: bool | None = None,
    base_config: dict | None = None,
) -> dict:
    if platform_name not in ASSETS:
        raise ValueError(f"Unsupported platform: {platform_name}")
    asset = ASSETS[platform_name]
    resolved_out = out_dir.resolve()

    resources: dict[str, str] = {
        str(resolved_out / "bin" / asset.binary_name): f"ripgrep/bin/{asset.binary_name}",
    }
    for license_name in LICENSE_FILES:
        resources[str(resolved_out / "licenses" / license_name)] = (
            f"ripgrep/licenses/{license_name}"
        )

    config: dict[str, object] = copy.deepcopy(base_config) if base_config is not None else {}
    existing_bundle = config.get("bundle")
    if existing_bundle is None:
        bundle: dict[str, object] = {}
    elif isinstance(existing_bundle, dict):
        bundle = existing_bundle
    else:
        raise ValueError("Expected 'bundle' in base Tauri config to be a JSON object")

    existing_resources = bundle.get("resources")
    if existing_resources is None:
        merged_resources = resources
    elif isinstance(existing_resources, dict):
        merged_resources = {**existing_resources, **resources}
    else:
        raise ValueError("Cannot merge ripgrep resources into non-object bundle.resources")

    bundle["resources"] = merged_resources
    if create_updater_artifacts is not None:
        bundle["createUpdaterArtifacts"] = create_updater_artifacts

    config["bundle"] = bundle
    if app_version:
        config["version"] = app_version
    return config


def prepare_ripgrep(
    *,
    platform_name: str,
    out_dir: pathlib.Path,
    download_fn=_download_file,
) -> pathlib.Path:
    if platform_name not in ASSETS:
        raise ValueError(f"Unsupported platform: {platform_name}")
    asset = ASSETS[platform_name]
    out_dir.mkdir(parents=True, exist_ok=True)

    if _is_cached(asset, out_dir):
        return out_dir

    url = f"{RELEASE_BASE_URL}/{asset.filename}"
    with tempfile.TemporaryDirectory() as tmp:
        archive_path = pathlib.Path(tmp) / asset.filename
        download_fn(url, archive_path)
        verify_sha256(archive_path, asset.sha256)
        if asset.archive_type == "tar.gz":
            extract_macos_tarball(archive_path, out_dir, asset)
        elif asset.archive_type == "zip":
            extract_windows_zip(archive_path, out_dir, asset)
        else:
            raise ValueError(f"Unsupported archive type: {asset.archive_type}")

    stamp_path = out_dir / ".ripgrep-stamp.json"
    stamp_path.write_text(
        json.dumps(
            {
                "version": RIPGREP_VERSION,
                "platform": asset.platform,
                "sha256": asset.sha256,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    return out_dir


def _parse_bool(raw: str | None) -> bool | None:
    if raw is None:
        return None
    lowered = raw.strip().lower()
    if lowered == "true":
        return True
    if lowered == "false":
        return False
    raise argparse.ArgumentTypeError(f"Expected true or false, got: {raw}")


def _load_base_config(path: pathlib.Path) -> dict:
    if not path.is_file():
        raise FileNotFoundError(f"Base Tauri config to merge does not exist: {path}")
    loaded = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(loaded, dict):
        raise ValueError(f"Expected JSON object in base Tauri config: {path}")
    return loaded


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--platform",
        choices=tuple(ASSETS.keys()),
        default=None,
        help="Target platform (defaults to current host).",
    )
    parser.add_argument(
        "--out-dir",
        type=pathlib.Path,
        default=None,
        help="Directory where ripgrep binary and license notices are staged.",
    )
    parser.add_argument(
        "--tauri-config-out",
        type=pathlib.Path,
        default=None,
        help="Optional path to write a Tauri --config JSON overlay.",
    )
    parser.add_argument(
        "--merge-tauri-config",
        type=pathlib.Path,
        default=None,
        help="Optional existing Tauri --config JSON overlay to merge bundle.resources into.",
    )
    parser.add_argument(
        "--app-version",
        default=None,
        help="Optional Bricks Desktop version override for the Tauri config.",
    )
    parser.add_argument(
        "--create-updater-artifacts",
        type=_parse_bool,
        default=None,
        help="Optional boolean override for bundle.createUpdaterArtifacts.",
    )
    args = parser.parse_args(argv)

    platform_name = args.platform or detect_platform()
    default_out = pathlib.Path(__file__).resolve().parent.parent / ".ripgrep" / platform_name
    out_dir = args.out_dir or default_out

    prepare_ripgrep(platform_name=platform_name, out_dir=out_dir)

    if args.tauri_config_out:
        base_config = _load_base_config(args.merge_tauri_config) if args.merge_tauri_config else None
        config = build_tauri_config(
            platform_name=platform_name,
            out_dir=out_dir,
            app_version=args.app_version,
            create_updater_artifacts=args.create_updater_artifacts,
            base_config=base_config,
        )
        args.tauri_config_out.parent.mkdir(parents=True, exist_ok=True)
        args.tauri_config_out.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")

    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
