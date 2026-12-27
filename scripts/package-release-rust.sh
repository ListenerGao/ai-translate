#!/usr/bin/env bash
# 打 Rust 版 Apple Silicon 发布包（Goal 10 CP6）：
# App 自带原生 arm64 的 AITranslate、aitd、ait 和固定版本 llama-server，不含 Node.js 和旧服务脚本。
# 用法：scripts/package-release-rust.sh [--no-zip]
# 产出：release/AI-Translate-<版本>-macos-arm64.zip
set -euo pipefail

ZIP=true
case "${1:-}" in
  "") ;;
  --no-zip) ZIP=false ;;
  *) echo "用法：scripts/package-release-rust.sh [--no-zip]" >&2; exit 1 ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/release"
CACHE="$OUT/cache"
LLAMA_TAG="b11669"
LLAMA_SHA256="dbed55493d72bc1ba2babc8770d669c2289b5bc4ee9fb2a4dfc158d45b7d13fd"
LLAMA_URL="https://github.com/ggml-org/llama.cpp/releases/download/$LLAMA_TAG/llama-$LLAMA_TAG-bin-macos-arm64.tar.gz"
INFO="$ROOT/apps/desktop/Info.plist"
VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$INFO")"
BUILD="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$INFO")"
NAME="AI-Translate-$VERSION-macos-arm64"
STAGE="$OUT/$NAME"
APP="$STAGE/AI Translate.app"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
BIN="$TARGET_DIR/release"

# 按 .nvmrc 找 nvm 里的 Node（仅构建纯 TS 浏览器插件用，不打进发布包）
node_path() {
  if command -v node >/dev/null 2>&1; then
    local ver
    ver="$(node -v | sed 's/^v//')"
    if [[ "${ver%%.*}" -ge 22 ]]; then
      command -v node
      return
    fi
  fi
  set +u
  export NVM_DIR="${NVM_DIR:-$HOME/.nvm}"
  local script
  for script in "$NVM_DIR/nvm.sh" "$(brew --prefix nvm 2>/dev/null)/nvm.sh"; do
    # shellcheck disable=SC1090
    [[ -s "$script" ]] && source "$script" >/dev/null 2>&1 && break
  done
  command -v nvm >/dev/null 2>&1 || { echo "找不到 Node 22：先安装 nvm 并运行 nvm install" >&2; exit 1; }
  nvm which "$(cat "$ROOT/.nvmrc")" 2>/dev/null | tail -1
  set -u
}

# llama-server 用到的库：顺着 otool -L 里的 @rpath 依赖查找
llama_files() {
  python3 - "$1" <<'PY'
import os, subprocess, sys
src = sys.argv[1]
need, todo = set(), ["llama-server"]
while todo:
    name = todo.pop()
    if name in need:
        continue
    need.add(name)
    lines = subprocess.run(["otool", "-L", os.path.join(src, name)], capture_output=True, text=True, check=True).stdout.splitlines()[1:]
    for line in lines:
        dep = line.strip().split(" ")[0]
        if dep.startswith("@rpath/"):
            todo.append(dep[len("@rpath/"):])
print("\n".join(sorted(need)))
PY
}

check_binary() {
  local path="$1"
  lipo -archs "$path" | grep -qw arm64 || { echo "不是 arm64 二进制：$path" >&2; exit 1; }
  local bad
  bad="$(otool -L "$path" | tail -n +2 | awk '{print $1}' | grep -Ev '^(/System/Library/|/usr/lib/|@rpath/|@loader_path/)' || true)"
  if [[ -n "$bad" ]]; then
    echo "发现非系统动态库依赖（$path）：$bad" >&2
    exit 1
  fi
}

commit="$(GIT_CONFIG_GLOBAL=/dev/null git -C "$ROOT" rev-parse --short HEAD)"
dirty="$([[ -n "$(GIT_CONFIG_GLOBAL=/dev/null git -C "$ROOT" status --porcelain)" ]] && echo true || echo false)"
rustc_version="$(rustc --version)"

# 校验 Cargo workspace 版本与 Info.plist 一致
cargo_ver="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
[[ "$cargo_ver" == "$VERSION" ]] || { echo "Cargo.toml 版本（$cargo_ver）与 Info.plist（$VERSION）不一致" >&2; exit 1; }

echo "1/6 构建插件（纯 TypeScript）"
if [[ "${AIT_SKIP_EXT_BUILD:-0}" != "1" ]]; then
  node="$(node_path)"
  [[ -x "$node" ]] || { echo "找不到 Node $(cat "$ROOT/.nvmrc")" >&2; exit 1; }
  "$node" "$ROOT/apps/extension/build.mjs" >/dev/null
fi
[[ -f "$ROOT/apps/extension/dist/manifest.json" ]] || { echo "缺少插件构建产物" >&2; exit 1; }
ext_ver="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$ROOT/apps/extension/dist/manifest.json")"
[[ "$ext_ver" == "$VERSION" ]] || { echo "插件 dist/manifest.json 版本（$ext_ver）与 Info.plist（$VERSION）不一致，请重新构建插件" >&2; exit 1; }

echo "2/6 构建 Rust 桌面端、aitd 和 ait（release）"
# 桌面端（需 rustls 下载模型）与仅连本机的 aitd/ait 分开构建，避免 Cargo feature unification 把 rustls 编进 aitd/ait
cargo build --manifest-path "$ROOT/Cargo.toml" --locked --release -p aitd -p ait >/dev/null
cargo build --manifest-path "$ROOT/Cargo.toml" --locked --release -p ai-translate-desktop >/dev/null
for name in AITranslate aitd ait; do
  [[ -x "$BIN/$name" ]] || { echo "缺少构建产物：$BIN/$name" >&2; exit 1; }
  check_binary "$BIN/$name"
done

echo "3/6 准备 llama.cpp $LLAMA_TAG"
mkdir -p "$CACHE"
tarball="$CACHE/llama-$LLAMA_TAG-bin-macos-arm64.tar.gz"
if ! echo "$LLAMA_SHA256  $tarball" | shasum -a 256 -c - >/dev/null 2>&1; then
  curl -fL --retry 3 -o "$tarball.part" "$LLAMA_URL"
  if ! echo "$LLAMA_SHA256  $tarball.part" | shasum -a 256 -c - >/dev/null; then
    rm -f "$tarball.part"
    echo "llama.cpp 发布包的 sha256 对不上：$LLAMA_URL" >&2
    exit 1
  fi
  mv "$tarball.part" "$tarball"
fi
llama_dir="$CACHE/llama-$LLAMA_TAG"
if [[ ! -x "$llama_dir/llama-server" ]]; then
  rm -rf "$llama_dir" "$CACHE/extract"
  mkdir -p "$CACHE/extract"
  tar -xzf "$tarball" -C "$CACHE/extract"
  mv "$CACHE/extract/llama-$LLAMA_TAG" "$llama_dir"
  rmdir "$CACHE/extract"
fi
check_binary "$llama_dir/llama-server"

echo "4/6 组装 App（不含 Node 和旧服务脚本）"
rm -rf "$STAGE"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Licenses" "$APP/Contents/Helpers/llama"
helpers="$APP/Contents/Helpers"
licenses="$APP/Contents/Resources/Licenses"
cp "$INFO" "$APP/Contents/Info.plist"
cp "$ROOT/apps/desktop/Resources/AppIcon.icns" "$APP/Contents/Resources/AppIcon.icns"
cp "$BIN/AITranslate" "$APP/Contents/MacOS/AITranslate"
cp "$BIN/aitd" "$BIN/ait" "$helpers/"
while IFS= read -r file; do
  cp -P "$llama_dir/$file" "$helpers/llama/"
  if [[ -L "$llama_dir/$file" ]]; then
    cp "$llama_dir/$(readlink "$llama_dir/$file")" "$helpers/llama/"
  fi
done < <(llama_files "$llama_dir")
while IFS= read -r -d '' lib; do
  check_binary "$lib"
done < <(find "$helpers/llama" -type f -name '*.dylib' -print0)
cp "$llama_dir/LICENSE" "$licenses/llama.cpp-LICENSE"
cp "$ROOT/LICENSE" "$licenses/ai-translate-LICENSE"

# 导出静态链接的 Rust 第三方 crate 许可清单（限定 Apple Silicon macOS 目标平台）
cargo metadata --manifest-path "$ROOT/Cargo.toml" --locked --offline --filter-platform aarch64-apple-darwin --format-version 1 | python3 -c '
import json, sys
meta = json.load(sys.stdin)
ws = set(meta["workspace_members"])
rows = []
for pkg in meta["packages"]:
    if pkg["id"] in ws:
        continue
    lic = pkg.get("license") or pkg.get("license_file") or "UNKNOWN"
    repo = pkg.get("repository") or pkg.get("homepage") or ""
    rows.append((pkg["name"], pkg["version"], lic, repo))
rows.sort()
with open(sys.argv[1], "w", encoding="utf-8") as f:
    f.write("# Rust 第三方 Crate 许可清单（由 Cargo.lock 生成）\n\n")
    for name, ver, lic, repo in rows:
        tail = f" ({repo})" if repo else ""
        f.write(f"- {name} {ver}: {lic}{tail}\n")
' "$licenses/rust-crates-NOTICES.txt"

# 校验包内不存在 Node 或旧 JS 服务脚本
if find "$APP" \( -name 'node' -o -name '*.mjs' -o -path '*/Resources/Runtime*' \) | grep -q .; then
  echo "发布包包含不应存在的 Node 或旧服务脚本" >&2
  exit 1
fi

echo "5/6 签名（由内到外：llama 库、llama-server、aitd、ait、App）"
targets=()
while IFS= read -r -d '' file; do targets+=("$file"); done < <(find "$helpers/llama" -type f -name '*.dylib' -print0)
targets+=("$helpers/llama/llama-server" "$helpers/aitd" "$helpers/ait" "$APP")
"$ROOT/scripts/install-desktop.sh" sign "${targets[@]}"
codesign --verify --deep --strict "$APP"

echo "6/6 打包"
cp -R "$ROOT/apps/extension/dist" "$STAGE/Chrome 插件"
cp "$ROOT/LICENSE" "$STAGE/LICENSE"
cat > "$STAGE/使用说明.txt" <<EOF
AI Translate $VERSION（Build $BUILD，Rust 原生版）· 本地离线翻译，翻译内容不出本机

需要：Apple Silicon（M 系列芯片）的 Mac，macOS 14 以上；模型约占 1.3 GB 磁盘。
本发布包内置原生 arm64 翻译服务（aitd）、命令行（ait）与 llama-server，无需 Node.js。

安装
1. 把「AI Translate.app」拖进「应用程序」文件夹，从那里打开（直接在「下载」里打开会被要求先拖进去）。
2. 第一次打开时系统会说无法验证开发者（App 没有做付费的苹果公证）：打开「系统设置 → 隐私与安全性」，
   在下面找到 AI Translate，点「仍要打开」，再确认一次。以后就不会再拦。
3. 按引导下载模型（Index-Translate-2B 的 Q4_K_M，约 1.3 GB），下完就能翻译；菜单栏会出现「中→A」图标。
   访问不了 Hugging Face 时，到「设置 → 模型」把下载地址换成镜像（如 https://hf-mirror.com）。

Chrome / Edge 插件（网页边滑边翻、划词）
1. 先把「Chrome 插件」文件夹放到一个不会删的位置（比如「文稿」），浏览器每次都从那里读。
2. 打开 chrome://extensions（或 edge://extensions），打开「开发者模式」，点「加载已解压的扩展程序」，选这个文件夹。
3. 打开 AI Translate 的「设置 → 翻译服务」，核对「本机翻译服务地址」（默认 http://127.0.0.1:8790），
   点「复制密钥」，粘贴到插件设置的「密钥」，点「保存」，再点「测试连接」。
4. 插件要 AI Translate 开着才能翻译（本机翻译服务由它启动）；关掉后插件会提示打开它。

划词翻译与翻译窗口
默认目标语言为「自动翻译」（原文英文自动译为简体中文，原文中文自动译为英语），也可随时手动切换。
在任何 App 里选中文字按 ⌥D，鼠标旁边弹出译文；第一次按时按提示到「系统设置 → 隐私与安全性 → 辅助功能」打开 AI Translate。
按 ⌥A 打开翻译窗口；快捷键在「设置 → 快捷键」里改。

命令行（可选）
「设置 → 通用」点「安装」，终端里就能用 ait，比如 ait "Hello world"。

更新与回退
退出 AI Translate，用新版本替换「应用程序」里的 App 再打开；模型、缓存、术语表、设置、快捷键和密钥均兼容保留。
用插件的话，同步替换「Chrome 插件」文件夹后，在 chrome://extensions 点 AI Translate 的刷新按钮。
若 8790 端口被占用，App 会自动换端口，请到「设置 → 翻译服务」核对并复制服务地址。

隐私
翻译全部在本机完成。只有下载模型时联网（Hugging Face 或你填的镜像），不发送任何翻译内容。

源码和更多说明：https://github.com/ListenerGao/ai-translate（MIT 许可证）
EOF
cat > "$STAGE/THIRD_PARTY_NOTICES.md" <<EOF
# 第三方组件

AI Translate 自己的代码以 MIT 许可证发布（见 \`LICENSE\`）。本发布包不含 Node.js，App 内置或静态链接了以下第三方组件，许可证与清单位于 \`AI Translate.app/Contents/Resources/Licenses/\`：

| 组件 | 版本 | 用途 | 许可证 |
|---|---|---|---|
| llama.cpp | $LLAMA_TAG（官方 macOS arm64 发布包） | 运行翻译模型（llama-server 和它的动态库） | MIT（见 \`llama.cpp-LICENSE\`） |
| Rust 第三方 crates | 锁定于 \`Cargo.lock\` | 桌面界面绑定、本机 HTTP 服务、SQLite 缓存与命令行工具 | MIT / Apache-2.0 / Unicode-3.0 等宽松许可（完整清单见 \`rust-crates-NOTICES.txt\`） |

模型 Index-Translate-2B 不在包里，由 App 从 Hugging Face（IndexTeam/Index-Translate-2B-GGUF）下载，使用条款以它在 Hugging Face 上的说明为准。
EOF
python3 - "$STAGE" "$VERSION" "$BUILD" "$commit" "$dirty" "$LLAMA_TAG" "$rustc_version" <<'PY'
import hashlib, json, os, sys, time
stage, version, build, commit, dirty, llama, rustc = sys.argv[1:8]
files = {}
for base, dirs, names in os.walk(stage):
    for name in names:
        path = os.path.join(base, name)
        if os.path.islink(path) or name == "release-manifest.json":
            continue
        with open(path, "rb") as f:
            files[os.path.relpath(path, stage)] = hashlib.sha256(f.read()).hexdigest()
manifest = {
    "app": "AI Translate", "variant": "rust", "version": version, "build": build, "architecture": "arm64",
    "source": {"repository": "https://github.com/ListenerGao/ai-translate", "commit": commit, "uncommitted_changes": dirty == "true"},
    "runtime": {"rustc": rustc, "llama.cpp": llama},
    "signing": "self-signed: AI Translate Local Signing（未做苹果公证）",
    "created": time.strftime("%Y-%m-%d %H:%M", time.localtime()),
    "files": dict(sorted(files.items())),
}
with open(os.path.join(stage, "release-manifest.json"), "w", encoding="utf-8") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
rm -f "$OUT/$NAME.zip"
if [[ $ZIP == false ]]; then
  echo "已组装（没打 zip）：$STAGE（App $(du -sh "$APP" | cut -f1 | tr -d ' ')；源码 $commit$([[ $dirty == true ]] && echo '，有未提交的改动')）"
  exit 0
fi
(cd "$OUT" && ditto -c -k --sequesterRsrc --keepParent "$NAME" "$NAME.zip")
echo "已打包：$OUT/$NAME.zip（$(du -h "$OUT/$NAME.zip" | cut -f1 | tr -d ' ')；App 解开 $(du -sh "$APP" | cut -f1 | tr -d ' ')；源码 $commit$([[ $dirty == true ]] && echo '，有未提交的改动')）"
