#!/usr/bin/env python3
"""校验「说吧！」JavaScript 供应商插件目录。"""

import argparse
import base64
import hashlib
import ipaddress
import json
import re
import sys
from pathlib import Path

ID = re.compile(r"^[a-z0-9](?:[a-z0-9.-]{0,62}[a-z0-9])?$")
WINDOWS_RESERVED_STEMS = {
    "con", "prn", "aux", "nul",
    *(f"com{i}" for i in range(1, 10)),
    *(f"lpt{i}" for i in range(1, 10)),
}
ACTION_ID = re.compile(r"^[A-Za-z0-9.-]{1,64}$")
COOKIE_NAME = re.compile(r"^[!#$%&'*+\-.^_`|~0-9A-Za-z]{1,128}$")
HOST = re.compile(r"^(?:\*\.)?[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?$")
PERMISSIONS = {"network", "localNetwork", "browserSession", "cookies"}
NATIVE_EXTENSIONS = {".exe", ".dll", ".so", ".dylib", ".com", ".scr", ".msi", ".node", ".wasm"}
NATIVE_MAGICS = (
    b"MZ", b"\x7fELF", b"\xfe\xed\xfa\xce", b"\xce\xfa\xed\xfe",
    b"\xfe\xed\xfa\xcf", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
)
PACKAGE_DECLARATION = "sayit-package.json"


def fail(message: str) -> None:
    raise ValueError(message)


def is_valid_id(value: object) -> bool:
    if not isinstance(value, str) or not ID.fullmatch(value) or ".." in value:
        return False
    stem = value.split(".", 1)[0]
    return stem not in WINDOWS_RESERVED_STEMS


def is_forbidden_public_host(value: str) -> bool:
    host = value[2:] if value.startswith("*.") else value
    lower = host.lower()
    if lower == "localhost" or lower.endswith(".localhost"):
        return True
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return False
    if ip.version == 4:
        octets = ip.packed
        is_cgnat = octets[0] == 100 and (octets[1] & 0b1100_0000) == 64
        return (
            ip.is_private
            or ip.is_loopback
            or ip.is_link_local
            or ip.is_unspecified
            or ip.is_multicast
            or host == "255.255.255.255"
            or is_cgnat
        )
    return (
        ip.is_private
        or ip.is_loopback
        or ip.is_link_local
        or ip.is_unspecified
        or ip.is_multicast
    )


def validate_sayit_package_declaration(root: Path) -> None:
    path = root / PACKAGE_DECLARATION
    if not path.is_file():
        fail(f"说吧包缺少 {PACKAGE_DECLARATION}")
    declaration = json.loads(path.read_text(encoding="utf-8"))
    if declaration != {"formatVersion": 1, "kind": "provider-plugin", "entry": "manifest.json"}:
        fail("供应商插件必须声明 formatVersion=1、kind=provider-plugin、entry=manifest.json")


def normalized_manifest(data: dict) -> dict:
    value = json.loads(json.dumps(data))
    provider = value.setdefault("provider", {})
    provider.setdefault("authKind", "custom")
    provider.setdefault("capabilities", ["asr"])
    provider.setdefault("config", {})
    provider.setdefault("configFields", [])
    provider.setdefault("actions", [])
    for cap in value.setdefault("capabilities", []):
        if isinstance(cap, dict):
            cap.setdefault("operations", [])
            cap.setdefault("features", [])
            cap.setdefault("tags", [])
            cap.setdefault("modelDiscovery", False)
    value.setdefault("models", [])
    runtime = value.setdefault("runtime", {})
    runtime.setdefault("kind", "javascript")
    runtime.setdefault("hostApiVersion", 1)
    runtime.setdefault("permissions", [])
    runtime.setdefault("network", {})
    runtime["network"].setdefault("allowedHosts", [])
    return value


def signing_payload(data: dict) -> bytes:
    value = normalized_manifest(data)
    if "signature" in value:
        value["signature"]["value"] = ""
    canonical = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return b"sayit-plugin-signature-v1\n" + canonical.encode("utf-8")


def package_files(root: Path) -> set[str]:
    files: set[str] = set()
    for path in root.rglob("*"):
        if path.is_symlink():
            fail(f"插件包不能包含符号链接：{path}")
        if not path.is_file():
            continue
        relative = path.relative_to(root).as_posix()
        if path.suffix.lower() in NATIVE_EXTENSIONS:
            fail(f"插件包不能包含原生可执行文件、动态库或 WASM：{relative}")
        prefix = path.read_bytes()[:4]
        if any(prefix.startswith(magic) for magic in NATIVE_MAGICS):
            fail(f"插件包检测到原生二进制：{relative}")
        if relative != "manifest.json":
            files.add(relative)
    return files


def validate_integrity(root: Path, data: dict) -> str:
    integrity, signature = data.get("integrity"), data.get("signature")
    if not integrity:
        if signature:
            fail("签名插件必须提供 integrity")
        return "unsigned"
    if integrity.get("algorithm", "").lower() != "sha256":
        fail("integrity.algorithm 必须为 sha256")
    declared = integrity.get("files")
    if not isinstance(declared, dict) or not declared:
        fail("integrity.files 不能为空")
    actual = package_files(root)
    if actual != set(declared):
        fail(f"完整性清单与文件不一致：未声明={sorted(actual - set(declared))}，不存在={sorted(set(declared) - actual)}")
    for relative, expected in declared.items():
        digest = hashlib.sha256((root / relative).read_bytes()).hexdigest()
        if digest.lower() != str(expected).strip().lower():
            fail(f"文件哈希不匹配：{relative}")
    if not signature:
        return "integrity-only"
    if signature.get("algorithm", "").lower() != "ed25519":
        fail("signature.algorithm 必须为 ed25519")
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
    public = base64.b64decode(signature.get("publicKey", ""), validate=True)
    signed = base64.b64decode(signature.get("value", ""), validate=True)
    Ed25519PublicKey.from_public_bytes(public).verify(signed, signing_payload(data))
    return "signed"


def validate(root: Path) -> dict:
    root = root.resolve()
    validate_sayit_package_declaration(root)
    manifest_path = root / "manifest.json"
    if not manifest_path.is_file():
        fail("manifest.json 不存在")
    data = json.loads(manifest_path.read_text(encoding="utf-8"))
    api_version = data.get("apiVersion")
    if api_version != 5:
        fail("apiVersion 必须为 5；宿主不保留 v3/v4 执行兼容")
    provider = data.get("provider") or {}
    for label, value in (("插件", data.get("id")), ("供应商", provider.get("id"))):
        if not is_valid_id(value):
            fail(f"{label} ID 不合法（须以小写字母或数字起止，不含连续点号或系统保留名）：{value!r}")
    if not str(data.get("name", "")).strip() or not str(data.get("version", "")).strip():
        fail("name 和 version 不能为空")
    if "description" in data and not isinstance(data["description"], str):
        fail("description 如需声明必须为字符串，不能为 null 或其他类型")
    capabilities = set(provider.get("capabilities", []))
    if not capabilities & {"asr", "translation", "speech-translation", "customization", "ocr", "llm"}:
        fail("provider.capabilities 未声明受支持能力")
    if not isinstance(provider.get("config", {}), dict):
        fail("provider.config 必须是 JSON 对象")
    field_keys: set[str] = set()
    allowed_field_keys = {"key", "label", "fieldType", "secret"}
    for field in provider.get("configFields", []):
        key = field.get("key")
        if not isinstance(key, str) or not key or key in field_keys:
            fail(f"配置字段 key 为空或重复：{key!r}")
        field_keys.add(key)
        if not isinstance(field.get("label"), str) or not field["label"].strip():
            fail(f"配置字段 {key} 缺少 label")
        if field.get("fieldType") not in {"text", "password", "number", "boolean"}:
            fail(f"配置字段 {key} 的 fieldType 不受支持")
        if not isinstance(field.get("secret"), bool):
            fail(f"配置字段 {key} 必须显式声明布尔值 secret")
        unknown_keys = set(field) - allowed_field_keys
        if unknown_keys:
            fail(f"配置字段 {key} 包含宿主不支持的字段（会导致签名不一致）：{sorted(unknown_keys)}")
    actions = provider.get("actions", [])
    if len(actions) != len(set(actions)) or any(not isinstance(action, str) or not ACTION_ID.fullmatch(action) for action in actions):
        fail("provider.actions 包含非法或重复操作 ID")

    runtime = data.get("runtime") or {}
    if runtime.get("kind", "javascript") != "javascript" or runtime.get("hostApiVersion", 1) != 1:
        fail("runtime 必须为 javascript/hostApiVersion 1")
    permissions = set(runtime.get("permissions", []))
    if permissions - PERMISSIONS:
        fail(f"未知权限：{sorted(permissions - PERMISSIONS)}")
    allowed_hosts = (runtime.get("network") or {}).get("allowedHosts", [])
    if "network" in permissions and not allowed_hosts:
        fail("声明 network 权限时 allowedHosts 不能为空")
    if not isinstance(allowed_hosts, list) or any(not isinstance(host, str) or not HOST.fullmatch(host) or "/" in host or ":" in host for host in allowed_hosts):
        fail("allowedHosts 只能包含精确主机或 *.example.com 子域规则")
    for host in allowed_hosts:
        if is_forbidden_public_host(host):
            fail(f"allowedHosts 不能声明回环、内网或链路本地主机：{host}（本地服务请改用 localNetwork 权限）")
    entrypoint = runtime.get("entrypoint")
    if not isinstance(entrypoint, str) or not entrypoint:
        fail("runtime.entrypoint 不能为空")
    entry_path = Path(entrypoint)
    if entry_path.is_absolute() or ".." in entry_path.parts or entry_path.suffix.lower() not in {".js", ".mjs"}:
        fail("entrypoint 必须是插件目录内的 .js 或 .mjs 相对路径")
    resolved_entry = (root / entry_path).resolve()
    try:
        resolved_entry.relative_to(root)
    except ValueError:
        fail("entrypoint 不能通过符号链接跳出插件目录")
    if not resolved_entry.is_file():
        fail(f"插件入口不存在：{entrypoint}")

    browser = data.get("browserSession")
    if browser:
        if not {"browserSession", "cookies"}.issubset(permissions):
            fail("browserSession 必须声明 browserSession 和 cookies 权限")
        urls = [browser.get("loginUrl"), *browser.get("allowedUrls", [])]
        if len(urls) < 2 or any(not isinstance(url, str) or not url.startswith("https://") for url in urls):
            fail("网页登录 URL 必须是 HTTPS，且 allowedUrls 不能为空")
        if len(browser.get("initializationScript", "")) > 64 * 1024:
            fail("initializationScript 超过 64 KiB")
        required_cookie_names = browser.get("requiredCookieNames", [])
        if (
            not isinstance(required_cookie_names, list)
            or len(required_cookie_names) != len(set(required_cookie_names))
            or any(not isinstance(name, str) or not COOKIE_NAME.fullmatch(name) for name in required_cookie_names)
        ):
            fail("requiredCookieNames 只能包含不重复的合法 Cookie 名")
        captured = browser.get("capturedUrlCookie")
        if captured is not None:
            cookie_name = captured.get("cookieName") if isinstance(captured, dict) else None
            if not isinstance(cookie_name, str) or cookie_name not in required_cookie_names:
                fail("capturedUrlCookie.cookieName 必须同时出现在 requiredCookieNames 中")
        required = {"openLogin", "syncSession", "clearSession"}
        if not required.issubset(actions):
            fail(f"browserSession 必须声明操作：{sorted(required)}")

    source = data.get("source") or {}
    if source.get("namespace") != data.get("id"):
        fail("source.namespace 必须与插件 ID 一致")
    descriptors = data.get("capabilities")
    if not isinstance(descriptors, list):
        fail("capabilities 必须是数组")
    descriptor_ids: set[str] = set()
    descriptor_models: dict[str, tuple[str, str]] = {}
    for descriptor in descriptors:
        module_id = descriptor.get("moduleId")
        if not is_valid_id(module_id) or module_id in descriptor_ids:
            fail(f"capability moduleId 不合法或重复：{module_id!r}")
        descriptor_ids.add(module_id)
        kind = descriptor.get("kind")
        if kind not in {"speech-recognition", "translation", "speech-translation", "llm"}:
            fail(f"capability {module_id} 的 kind 不受支持")
        provider_ids = descriptor.get("providerIds")
        if provider_ids != [provider.get("id")]:
            fail(f"capability {module_id} 的 providerIds 必须只包含本插件供应商")
        model_id = descriptor.get("modelId")
        if not is_valid_id(model_id):
            fail(f"capability {module_id} 的 modelId 不合法")
        execution_modes = descriptor.get("executionModes")
        if not isinstance(execution_modes, list) or not execution_modes:
            fail(f"capability {module_id} 缺少 executionModes")
        if set(execution_modes) - {"request-response", "event-stream", "realtime"}:
            fail(f"capability {module_id} 含未知 executionMode")
        if "realtime" in execution_modes and kind not in {"speech-recognition", "speech-translation"}:
            fail(f"capability {module_id} 只有语音识别或同声传译可声明 realtime")
        if kind == "llm":
            if not module_id.startswith(f"{data['id']}."):
                fail(f"LLM module {module_id} 必须以插件 namespace 开头")
            if set(execution_modes) - {"request-response", "event-stream"}:
                fail(f"LLM module {module_id} 只允许 request-response/event-stream")
            input_kinds = descriptor.get("acceptedInputKinds")
            if not isinstance(input_kinds, list) or "text" not in input_kinds:
                fail(f"LLM module {module_id} 必须在 acceptedInputKinds 声明 text")
            if set(input_kinds) - {"text", "image", "audio", "video"}:
                fail(f"LLM module {module_id} 含未知 acceptedInputKinds")
            if not isinstance(descriptor.get("modelDiscovery", False), bool):
                fail(f"LLM module {module_id} 的 modelDiscovery 必须为布尔值")
        for field in ("operations", "features", "tags"):
            value = descriptor.get(field, [])
            if not isinstance(value, list) or any(not isinstance(item, str) or not item for item in value):
                fail(f"capability {module_id} 的 {field} 必须是非空字符串数组")
        if "pricing" in descriptor and not isinstance(descriptor["pricing"], dict):
            fail(f"capability {module_id} 的 pricing 如需声明必须为 JSON 对象")
        descriptor_models[module_id] = (kind, model_id)

    models = data.get("models")
    if not isinstance(models, list):
        fail("models 必须是数组")
    ocr_only = "ocr" in capabilities and capabilities <= {"ocr", "customization"}
    if not models and not ocr_only:
        fail("至少声明一个模型；纯 OCR 插件可省略模型")
    seen: set[str] = set()
    for model in models:
        model_id = model.get("id")
        if not is_valid_id(model_id) or model_id in seen:
            fail(f"模型 ID 不合法或重复：{model_id!r}")
        seen.add(model_id)
        if model.get("providerId") != provider.get("id"):
            fail(f"模型 {model_id} 的 providerId 不匹配")
        if not isinstance(model.get("label"), str) or not model["label"].strip():
            fail(f"模型 {model_id} 缺少 label")
        for field in ("isDefaultRealtime", "isDefaultFile"):
            if not isinstance(model.get(field), bool):
                fail(f"模型 {model_id} 的 {field} 必须是布尔值")
        capability_id = model.get("capabilityId")
        descriptor = descriptor_models.get(capability_id)
        if descriptor is None or descriptor[1] != model_id:
            fail(f"模型 {model_id} 的 capabilityId 不存在或坐标不匹配")
    if set(descriptor_models) != {model.get("capabilityId") for model in models}:
        fail("每个 capability 必须恰好由 models 条目引用")
    package_files(root)
    data["_trust"] = validate_integrity(root, data)
    return data


def main() -> int:
    parser = argparse.ArgumentParser(description="校验「说吧！」JavaScript 供应商插件")
    parser.add_argument("plugin_dir", type=Path)
    args = parser.parse_args()
    try:
        data = validate(args.plugin_dir)
    except Exception as error:
        print(f"INVALID: {error}", file=sys.stderr)
        return 1
    print(f"VALID: {data['id']} {data['version']} ({len(data['models'])} models, {data['_trust']})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
