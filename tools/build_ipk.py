#!/usr/bin/env python3
"""
构建标准 OpenWrt .ipk 安装包（纯 Python 标准库，零外部依赖）。
格式遵循 OpenWrt opkg 规范：外层 gzip tar 包含 ./debian-binary、./control.tar.gz、./data.tar.gz，
所有 tar 头统一为 POSIX ustar、uid=0/gid=0、固定 mtime，脚本统一 LF 换行。
"""

import hashlib
import io
import os
import pathlib
import re
import sys
import tarfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OPENWRT_DIR = ROOT / "openwrt"
DIST_DIR = ROOT / "dist"

PKG_NAME = "luci-app-node-quality"
PKG_ARCH = "aarch64_cortex-a53"
FIXED_MTIME = 1796730000  # 确定性构建时间戳


def read_cargo_version() -> str:
    cargo_toml = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^version\s*=\s*"([^"]+)"', cargo_toml, re.M)
    if not m:
        raise RuntimeError("Cannot find package version in Cargo.toml")
    return f"{m.group(1)}-1"


PKG_VERSION = read_cargo_version()

BIN_PATH = ROOT / "target" / "aarch64-unknown-linux-musl" / "release" / "node-quality"

EXEC_REL_PATHS = {
    "usr/bin/node-quality",
    "usr/libexec/rpcd/luci.node-quality",
}

CONTROL_EXECS = {"postinst", "prerm", "postrm"}

# 对外交付洁净度检查：不得含本机用户路径或外部通过环境变量指定的私有关键字
FORBIDDEN_MARKERS = [
    b"C:\\Users\\",
    b"C:/Users/",
    b"/Users/",
    b"/home/",
]
_extra_markers = os.environ.get("IPK_EXTRA_FORBIDDEN_MARKERS", "").strip()
if _extra_markers:
    for _tok in _extra_markers.split(","):
        _tok = _tok.strip()
        if _tok:
            FORBIDDEN_MARKERS.append(_tok.encode("utf-8"))


def normalize_lf(data: bytes) -> bytes:
    return data.replace(b"\r\n", b"\n")


def add_tar_bytes(tf: tarfile.TarFile, arcname: str, data: bytes, mode: int) -> None:
    ti = tarfile.TarInfo(name=arcname)
    ti.size = len(data)
    ti.mode = mode
    ti.uid = 0
    ti.gid = 0
    ti.uname = "root"
    ti.gname = "root"
    ti.mtime = FIXED_MTIME
    ti.type = tarfile.REGTYPE
    tf.addfile(ti, io.BytesIO(data))


def add_tar_dir(tf: tarfile.TarFile, arcname: str, mode: int = 0o755) -> None:
    ti = tarfile.TarInfo(name=arcname)
    ti.size = 0
    ti.mode = mode
    ti.uid = 0
    ti.gid = 0
    ti.uname = "root"
    ti.gname = "root"
    ti.mtime = FIXED_MTIME
    ti.type = tarfile.DIRTYPE
    tf.addfile(ti)


def build_tar_gz(entries: list[tuple[str, bytes, int]]) -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz", format=tarfile.USTAR_FORMAT, compresslevel=9) as tf:
        dirs_added: set[str] = set()
        for rel, data, mode in sorted(entries, key=lambda x: x[0]):
            parts = rel.split("/")
            for i in range(1, len(parts)):
                d = "./" + "/".join(parts[:i])
                if d not in dirs_added:
                    add_tar_dir(tf, d)
                    dirs_added.add(d)
            add_tar_bytes(tf, "./" + rel, data, mode)
    return buf.getvalue()


def main() -> int:
    if not BIN_PATH.is_file():
        print(f"ERROR: Release binary not found: {BIN_PATH}", file=sys.stderr)
        return 1

    bin_bytes = BIN_PATH.read_bytes()
    # 验证 ELF magic & AArch64 machine (e_machine == 183 / 0xb7 little-endian at offset 18)
    if len(bin_bytes) < 64 or bin_bytes[:4] != b"\x7fELF" or bin_bytes[4] != 2:
        print("ERROR: Binary is not a 64-bit ELF executable", file=sys.stderr)
        return 1
    e_machine = int.from_bytes(bin_bytes[18:20], "little")
    if e_machine != 183:
        print(f"ERROR: ELF machine is {e_machine}, expected 183 (AArch64)", file=sys.stderr)
        return 1

    # 收集 data 成员
    data_entries: list[tuple[str, bytes, int]] = [
        ("usr/bin/node-quality", bin_bytes, 0o755),
    ]
    for root_str, _, files in os.walk(OPENWRT_DIR):
        root_p = pathlib.Path(root_str)
        if root_p.name == "DEBIAN":
            continue
        for fn in sorted(files):
            fp = root_p / fn
            rel = fp.relative_to(OPENWRT_DIR).as_posix()
            if rel.startswith("DEBIAN/"):
                continue
            raw = normalize_lf(fp.read_bytes())
            for marker in FORBIDDEN_MARKERS:
                if marker in raw:
                    print(f"ERROR: Forbidden marker {marker!r} found in {rel}", file=sys.stderr)
                    return 1
            mode = 0o755 if rel in EXEC_REL_PATHS else 0o644
            data_entries.append((rel, raw, mode))

    installed_size = sum(len(d) for _, d, _ in data_entries)
    data_tar_gz = build_tar_gz(data_entries)

    # 收集 control 成员
    control_text = (
        f"Package: {PKG_NAME}\n"
        f"Version: {PKG_VERSION}\n"
        f"Depends: libc, luci-base, rpcd\n"
        f"Section: luci\n"
        f"Architecture: {PKG_ARCH}\n"
        f"Installed-Size: {installed_size}\n"
        f"Description: OpenClash node IP purity, multi-thread speedtest and 3D weighted fallback optimizer with LuCI UI.\n"
    ).encode("utf-8")

    ctrl_entries: list[tuple[str, bytes, int]] = [("control", control_text, 0o644)]
    debian_dir = OPENWRT_DIR / "DEBIAN"
    for fn in sorted(os.listdir(debian_dir)):
        fp = debian_dir / fn
        if not fp.is_file():
            continue
        raw = normalize_lf(fp.read_bytes())
        mode = 0o755 if fn in CONTROL_EXECS else 0o644
        ctrl_entries.append((fn, raw, mode))

    control_tar_gz = build_tar_gz(ctrl_entries)
    debian_binary = b"2.0\n"

    DIST_DIR.mkdir(parents=True, exist_ok=True)
    ipk_name = f"{PKG_NAME}_{PKG_VERSION}_{PKG_ARCH}.ipk"
    ipk_path = DIST_DIR / ipk_name

    # OpenWrt opkg 标准封装：外层 gzip tar
    with tarfile.open(ipk_path, mode="w:gz", format=tarfile.USTAR_FORMAT, compresslevel=9) as outer:
        add_tar_bytes(outer, "./debian-binary", debian_binary, 0o644)
        add_tar_bytes(outer, "./control.tar.gz", control_tar_gz, 0o644)
        add_tar_bytes(outer, "./data.tar.gz", data_tar_gz, 0o644)

    ipk_bytes = ipk_path.read_bytes()
    ipk_sha = hashlib.sha256(ipk_bytes).hexdigest()
    bin_sha = hashlib.sha256(bin_bytes).hexdigest()
    sums_path = DIST_DIR / "SHA256SUMS.txt"
    sums_path.write_text(f"{ipk_sha}  {ipk_name}\n", encoding="utf-8", newline="\n")

    # 回读验证外层与内层全部成员完整可读
    with tarfile.open(ipk_path, mode="r:gz") as outer:
        names = outer.getnames()
        assert names == ["./debian-binary", "./control.tar.gz", "./data.tar.gz"], f"Bad outer members: {names}"
        d_raw = outer.extractfile("./data.tar.gz").read()
        with tarfile.open(fileobj=io.BytesIO(d_raw), mode="r:gz") as dtf:
            data_members = [m.name for m in dtf.getmembers() if m.isfile()]
        c_raw = outer.extractfile("./control.tar.gz").read()
        with tarfile.open(fileobj=io.BytesIO(c_raw), mode="r:gz") as ctf:
            ctrl_members = [m.name for m in ctf.getmembers() if m.isfile()]

    print(f"BUILD_IPK_PASS|{ipk_path}")
    print(f"BIN_ELF|bytes={len(bin_bytes)}|sha256={bin_sha}")
    print(f"IPK_PKG|bytes={len(ipk_bytes)}|installed_size={installed_size}|sha256={ipk_sha}")
    print(f"CTRL_FILES|{', '.join(ctrl_members)}")
    print(f"DATA_FILES|{', '.join(data_members)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
