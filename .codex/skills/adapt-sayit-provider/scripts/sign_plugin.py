#!/usr/bin/env python3
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

from validate_plugin import package_files, signing_payload, validate


def load_or_create_key(path: Path) -> Ed25519PrivateKey:
    if path.exists():
        loaded = serialization.load_pem_private_key(path.read_bytes(), password=None)
        if not isinstance(loaded, Ed25519PrivateKey):
            raise SystemExit(f"私钥必须是 Ed25519 PEM 格式：{path}")
        return loaded
    key = Ed25519PrivateKey.generate()
    path.parent.mkdir(parents=True, exist_ok=True)
    pem_bytes = key.private_bytes(
        serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    )
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        os.write(fd, pem_bytes)
    finally:
        os.close(fd)
    try:
        os.chmod(path, 0o600)
    except OSError:
        pass
    print(f"CREATED PRIVATE KEY: {path}")
    return key


def ensure_within(path: Path, workspace: Path, label: str) -> None:
    try:
        path.relative_to(workspace)
    except ValueError as error:
        raise SystemExit(f"{label} 必须位于当前工作目录内：{workspace}") from error


def main() -> int:
    parser = argparse.ArgumentParser(description="计算哈希并使用 Ed25519 签名说吧插件包")
    parser.add_argument("plugin_dir", type=Path)
    parser.add_argument("--private-key", type=Path, required=True)
    parser.add_argument("--key-id", required=True)
    parser.add_argument("--work-root", type=Path, required=True)
    args = parser.parse_args()
    workspace = args.work_root.resolve()
    root = args.plugin_dir.resolve()
    private_key_path = args.private_key.resolve()
    ensure_within(root, workspace, "plugin_dir")
    ensure_within(private_key_path, workspace, "private-key")
    try:
        private_key_path.relative_to(root)
        raise SystemExit("私钥不能放在插件包目录内")
    except ValueError:
        pass
    manifest_path = root / "manifest.json"
    data = json.loads(manifest_path.read_text(encoding="utf-8"))
    data.pop("integrity", None)
    data.pop("signature", None)
    files = {}
    for relative in sorted(package_files(root)):
        path = root / relative
        if path.is_symlink():
            raise SystemExit(f"插件包不能包含符号链接：{relative}")
        files[relative] = hashlib.sha256(path.read_bytes()).hexdigest()
    data["integrity"] = {"algorithm": "sha256", "files": files}
    key = load_or_create_key(private_key_path)
    public = key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    data["signature"] = {
        "algorithm": "ed25519",
        "keyId": args.key_id,
        "publicKey": base64.b64encode(public).decode("ascii"),
        "value": "",
    }
    data["signature"]["value"] = base64.b64encode(key.sign(signing_payload(data))).decode("ascii")
    manifest_path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    validated = validate(root)
    print(f"SIGNED: {validated['id']} {validated['version']} ({validated['_trust']})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
