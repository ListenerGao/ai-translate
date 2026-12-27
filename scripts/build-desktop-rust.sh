#!/bin/bash
# 本地开发包。每次构建使用独立目录，避免覆盖正在运行的版本。
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release -p ai-translate-desktop -p aitd -p ait
bin="${CARGO_TARGET_DIR:-target}/release"
mkdir -p apps/desktop-rust/build
# 清理早期的未运行 dev.* 构建残留，只保留最近 1 份
for old in apps/desktop-rust/build/dev.*; do
  [[ -d "$old" ]] || continue
  pgrep -f "^$(pwd)/$old/" >/dev/null 2>&1 || rm -rf "$old"
done
stage="$(mktemp -d apps/desktop-rust/build/dev.XXXXXXXX)"
app="$stage/AI Translate.app"
contents="$app/Contents"
helpers="$contents/Helpers"
mkdir -p "$contents/MacOS" "$contents/Resources" "$helpers"
cp apps/desktop/Info.plist "$contents/"
cp apps/desktop/Resources/AppIcon.icns "$contents/Resources/"
cp "$bin/AITranslate" "$contents/MacOS/"
cp "$bin/aitd" "$bin/ait" "$helpers/"
for executable in "$helpers/aitd" "$helpers/ait"; do
  codesign --force --sign - "$executable"
done

# 复用 release 缓存，按 otool -L 仅拷贝 llama-server 实际依赖的动态库
llama_dir=release/cache/llama-b11669
archive=release/cache/llama-b11669-bin-macos-arm64.tar.gz
if [[ ! -x "$llama_dir/llama-server" && -f "$archive" ]]; then
  echo "dbed55493d72bc1ba2babc8770d669c2289b5bc4ee9fb2a4dfc158d45b7d13fd  $archive" | shasum -a 256 -c -
  mkdir -p release/cache/extract
  tar -xzf "$archive" -C release/cache/extract
  mv release/cache/extract/llama-b11669 "$llama_dir"
  rmdir release/cache/extract
fi
if [[ -x "$llama_dir/llama-server" ]]; then
  mkdir -p "$helpers/llama"
  while IFS= read -r file; do
    cp -P "$llama_dir/$file" "$helpers/llama/"
    if [[ -L "$llama_dir/$file" ]]; then
      cp "$llama_dir/$(readlink "$llama_dir/$file")" "$helpers/llama/"
    fi
  done < <(python3 - "$llama_dir" <<'PY'
import os, subprocess, sys
src = sys.argv[1]
need, todo = set(), ["llama-server"]
while todo:
    name = todo.pop()
    if name in need: continue
    need.add(name)
    for line in subprocess.run(["otool", "-L", os.path.join(src, name)], capture_output=True, text=True, check=True).stdout.splitlines()[1:]:
        dep = line.strip().split(" ")[0]
        if dep.startswith("@rpath/"): todo.append(dep[len("@rpath/"):])
print("\n".join(sorted(need)))
PY
)
  for lib in "$helpers/llama/"*.dylib; do
    if [[ ! -L "$lib" ]]; then codesign --force --sign - "$lib"; fi
  done
  codesign --force --sign - "$helpers/llama/llama-server"
else
  echo "本地未缓存 llama.cpp，运行时请设置 AIT_LLAMA_SERVER。" >&2
fi
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "$app"
