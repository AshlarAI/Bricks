#!/usr/bin/env python3
"""Unit tests for apps/bricks-desktop/scripts/prepare_ripgrep.py."""

from __future__ import annotations

import io
import json
import os
import pathlib
import stat
import sys
import tarfile
import tempfile
import unittest
import zipfile

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "apps" / "bricks-desktop" / "scripts"))

import prepare_cua_driver
import prepare_ripgrep


class PrepareRipgrepTests(unittest.TestCase):
    def _make_mac_tar(
        self,
        path: pathlib.Path,
        *,
        include_traversal: bool = False,
        include_symlink: bool = False,
        omit_license: str | None = None,
        omit_binary: bool = False,
    ) -> None:
        prefix = f"ripgrep-{prepare_ripgrep.RIPGREP_VERSION}-aarch64-apple-darwin"
        with tarfile.open(path, "w:gz") as tar:
            if include_traversal:
                bad = tarfile.TarInfo(f"{prefix}/../../evil")
                bad.size = 3
                tar.addfile(bad, io.BytesIO(b"bad"))
            if include_symlink:
                sym = tarfile.TarInfo(f"{prefix}/rg-link")
                sym.type = tarfile.SYMTYPE
                sym.linkname = "/etc/passwd"
                tar.addfile(sym)

            entries: list[tuple[str, int, bytes]] = [
                (f"{prefix}/doc/GUIDE.md", 0o644, b"guide"),
                (f"{prefix}/complete/_rg", 0o644, b"comp"),
            ]
            if not omit_binary:
                entries.append((f"{prefix}/rg", 0o644, b"macho-rg"))
            for name in prepare_ripgrep.LICENSE_FILES:
                if name != omit_license:
                    entries.append((f"{prefix}/{name}", 0o644, f"text-{name}".encode()))

            for rel, mode, data in entries:
                info = tarfile.TarInfo(rel)
                info.size = len(data)
                info.mode = mode
                tar.addfile(info, io.BytesIO(data))

    def _make_win_zip(
        self,
        path: pathlib.Path,
        *,
        include_traversal: bool = False,
        include_symlink: bool = False,
        omit_license: str | None = None,
        omit_binary: bool = False,
    ) -> None:
        prefix = f"ripgrep-{prepare_ripgrep.RIPGREP_VERSION}-x86_64-pc-windows-msvc"
        with zipfile.ZipFile(path, "w") as zf:
            if include_traversal:
                zf.writestr(f"{prefix}/../../evil.txt", b"bad")
            if include_symlink:
                sym = zipfile.ZipInfo(f"{prefix}/rg-link")
                sym.create_system = 3
                sym.external_attr = (stat.S_IFLNK | 0o777) << 16
                zf.writestr(sym, b"/etc/passwd")

            zf.writestr(f"{prefix}/doc/GUIDE.md", b"guide")
            if not omit_binary:
                zf.writestr(f"{prefix}/rg.exe", b"pe-rg")
            for name in prepare_ripgrep.LICENSE_FILES:
                if name != omit_license:
                    zf.writestr(f"{prefix}/{name}", f"text-{name}".encode())

    def test_pinned_version_and_checksums(self) -> None:
        self.assertEqual(prepare_ripgrep.RIPGREP_VERSION, "16.0.0")
        self.assertEqual(
            prepare_ripgrep.ASSETS["macos-arm64"].sha256,
            "5a145656d5067144001bfce6648767fd3254599aa736f1ffdb7fb907760b8ca1",
        )
        self.assertEqual(
            prepare_ripgrep.ASSETS["windows-x64"].sha256,
            "f418ae83e63046a94a7b5f3a44bf3a169f66e689164856ecee02547131c73931",
        )

    def test_extracts_macos_binary_and_licenses(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            tgz = root / "rg-mac.tar.gz"
            self._make_mac_tar(tgz)
            out_dir = root / "out"
            bin_path = prepare_ripgrep.extract_macos_tarball(tgz, out_dir)
            self.assertEqual(bin_path, out_dir / "bin" / "rg")
            self.assertTrue(bin_path.is_file())
            if os.name == "posix":
                self.assertEqual(stat.S_IMODE(bin_path.stat().st_mode), 0o755)
            for name in prepare_ripgrep.LICENSE_FILES:
                lic = out_dir / "licenses" / name
                self.assertTrue(lic.is_file())
                self.assertEqual(lic.read_text(encoding="utf-8"), f"text-{name}")
            self.assertFalse((out_dir / "GUIDE.md").exists())

    def test_rejects_path_traversal_and_symlinks_in_tarball(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            traversal = root / "traversal.tar.gz"
            self._make_mac_tar(traversal, include_traversal=True)
            with self.assertRaises(ValueError):
                prepare_ripgrep.extract_macos_tarball(traversal, root / "out1")

            symlink = root / "symlink.tar.gz"
            self._make_mac_tar(symlink, include_symlink=True)
            with self.assertRaises(ValueError):
                prepare_ripgrep.extract_macos_tarball(symlink, root / "out2")

    def test_rejects_missing_files_in_archives(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            no_lic = root / "no-lic.tar.gz"
            self._make_mac_tar(no_lic, omit_license="UNLICENSE")
            with self.assertRaises(FileNotFoundError):
                prepare_ripgrep.extract_macos_tarball(no_lic, root / "out1")

            no_bin = root / "no-bin.zip"
            self._make_win_zip(no_bin, omit_binary=True)
            with self.assertRaises(FileNotFoundError):
                prepare_ripgrep.extract_windows_zip(no_bin, root / "out2")

    def test_extracts_windows_binary_and_rejects_unsafe_zip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            good = root / "rg-win.zip"
            self._make_win_zip(good)
            out_dir = root / "win-out"
            exe = prepare_ripgrep.extract_windows_zip(good, out_dir)
            self.assertEqual(exe, out_dir / "bin" / "rg.exe")
            self.assertTrue(exe.is_file())
            for name in prepare_ripgrep.LICENSE_FILES:
                self.assertTrue((out_dir / "licenses" / name).is_file())

            traversal = root / "bad-traversal.zip"
            self._make_win_zip(traversal, include_traversal=True)
            with self.assertRaises(ValueError):
                prepare_ripgrep.extract_windows_zip(traversal, root / "bad1")

            symlink = root / "bad-symlink.zip"
            self._make_win_zip(symlink, include_symlink=True)
            with self.assertRaises(ValueError):
                prepare_ripgrep.extract_windows_zip(symlink, root / "bad2")

    def test_prepare_ripgrep_verifies_sha256_and_caches(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            src_zip = root / "src.zip"
            self._make_win_zip(src_zip)
            good_sha = prepare_ripgrep.sha256_file(src_zip)
            original = prepare_ripgrep.ASSETS["windows-x64"]
            prepare_ripgrep.ASSETS["windows-x64"] = prepare_ripgrep.RipgrepAsset(
                platform="windows-x64",
                filename="test-rg.zip",
                sha256=good_sha,
                archive_type="zip",
                binary_name="rg.exe",
            )
            try:
                calls = 0

                def fake_download(_url: str, dest: pathlib.Path) -> None:
                    nonlocal calls
                    calls += 1
                    dest.write_bytes(src_zip.read_bytes())

                out_dir = root / "cached"
                prepare_ripgrep.prepare_ripgrep(
                    platform_name="windows-x64",
                    out_dir=out_dir,
                    download_fn=fake_download,
                )
                self.assertEqual(calls, 1)

                # Cached stamp + files prevent second download.
                prepare_ripgrep.prepare_ripgrep(
                    platform_name="windows-x64",
                    out_dir=out_dir,
                    download_fn=fake_download,
                )
                self.assertEqual(calls, 1)

                # Removing a license notice invalidates the cache.
                (out_dir / "licenses" / "UNLICENSE").unlink()
                prepare_ripgrep.prepare_ripgrep(
                    platform_name="windows-x64",
                    out_dir=out_dir,
                    download_fn=fake_download,
                )
                self.assertEqual(calls, 2)

                # Bad SHA-256 fails loudly.
                prepare_ripgrep.ASSETS["windows-x64"] = prepare_ripgrep.RipgrepAsset(
                    platform="windows-x64",
                    filename="test-rg.zip",
                    sha256="0" * 64,
                    archive_type="zip",
                    binary_name="rg.exe",
                )
                with self.assertRaises(ValueError):
                    prepare_ripgrep.prepare_ripgrep(
                        platform_name="windows-x64",
                        out_dir=root / "bad-sha",
                        download_fn=fake_download,
                    )
            finally:
                prepare_ripgrep.ASSETS["windows-x64"] = original

    def test_merges_with_cua_driver_tauri_config(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            cua_dir = root / "cua"
            cua_dir.mkdir()
            rg_dir = root / "rg"
            rg_dir.mkdir()

            cua_cfg = prepare_cua_driver.build_tauri_config(
                platform_name="macos-arm64",
                out_dir=cua_dir,
                app_version="2026.12.10",
                create_updater_artifacts=True,
            )
            cua_cfg_path = root / "tauri-cua.json"
            cua_cfg_path.write_text(json.dumps(cua_cfg), encoding="utf-8")

            loaded_base = prepare_ripgrep._load_base_config(cua_cfg_path)
            merged = prepare_ripgrep.build_tauri_config(
                platform_name="macos-arm64",
                out_dir=rg_dir,
                base_config=loaded_base,
            )

            self.assertEqual(merged["version"], "2026.12.10")
            self.assertTrue(merged["bundle"]["createUpdaterArtifacts"])
            resources = merged["bundle"]["resources"]
            resolved_cua = cua_dir.resolve()
            resolved_rg = rg_dir.resolve()
            self.assertEqual(resources[str(resolved_cua / "CuaDriver.app")], "CuaDriver.app")
            self.assertEqual(resources[str(resolved_rg / "bin" / "rg")], "ripgrep/bin/rg")
            for name in prepare_ripgrep.LICENSE_FILES:
                self.assertEqual(
                    resources[str(resolved_rg / "licenses" / name)],
                    f"ripgrep/licenses/{name}",
                )

            with self.assertRaises(FileNotFoundError):
                prepare_ripgrep._load_base_config(root / "missing.json")

            with self.assertRaises(ValueError):
                prepare_ripgrep.build_tauri_config(
                    platform_name="windows-x64",
                    out_dir=rg_dir,
                    base_config={"bundle": {"resources": ["legacy-array"]}},
                )


if __name__ == "__main__":
    unittest.main()
