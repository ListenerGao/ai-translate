#!/bin/bash
# 本地开发包。每次构建使用独立目录，避免覆盖正在运行的版本。
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release -p ai-translate-desktop -p aitd -p ait
bin="${CARGO_TARGET_DIR:-target}/release"
mkdir -p apps/desktop-rust/build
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

# 复用 Goal 9 的本机缓存。开发环境也可用 AIT_LLAMA_SERVER 指定现成的模型服务。
archive=release/cache/llama-b11669-bin-macos-arm64.tar.gz
if [[ -f "$archive" ]]; then
  echo "dbed55493d72bc1ba2babc8770d669c2289b5bc4ee9fb2a4dfc158d45b7d13fd  $archive" | shasum -a 256 -c -
  mkdir "$helpers/llama"
  tar -xzf "$archive" -C "$helpers/llama" --strip-components 1 'llama-b11669/llama-server' 'llama-b11669/lib*.dylib'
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
