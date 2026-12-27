#!/usr/bin/env bash
# 下载 Index-Translate-2B 的 GGUF 到 $AIT_HOME/models，并按 Hugging Face 记录的 sha256 校验。
# 用法：scripts/download-model.sh [量化版本]，默认 Q8_0（另一个候选是 Q4_K_M）
# 访问不了 huggingface.co 时，设置 HF_ENDPOINT 换成镜像站。
set -euo pipefail

AIT_HOME="${AIT_HOME:-$HOME/Library/Application Support/ai-translate}"
HF_ENDPOINT="${HF_ENDPOINT:-https://huggingface.co}"
HF_ENDPOINT="${HF_ENDPOINT%/}"
REPO="IndexTeam/Index-Translate-2B-GGUF"
QUANT="${1:-Q8_0}"

[[ "$HF_ENDPOINT" =~ ^https://[^/[:space:]]+$ ]] || { echo "HF_ENDPOINT 必须是合法的 https:// 地址：$HF_ENDPOINT" >&2; exit 2; }
[[ "$QUANT" =~ ^[A-Za-z0-9_]{1,32}$ ]] || { echo "量化版本名不合法：$QUANT（应为字母、数字或下划线，如 Q8_0 / Q4_K_M）" >&2; exit 2; }

FILE="Index-Translate-2B.${QUANT}.gguf"
DEST="$AIT_HOME/models"

mkdir -p "$DEST"

meta="$(curl -fsSL --proto =https --proto-redir =https "$HF_ENDPOINT/api/models/$REPO/tree/main" \
  | python3 -c '
import json, sys
f = sys.argv[1]
items = json.load(sys.stdin)
hit = next((x for x in items if x.get("path") == f and isinstance(x.get("lfs"), dict)), None)
if not hit:
    sys.exit(f"仓库里找不到量化版本：{f}")
print(hit["lfs"]["oid"], hit["lfs"]["size"])
' "$FILE")"
read -r expected expected_size <<<"$meta"
[[ "$expected" =~ ^[0-9a-f]{64}$ ]] || { echo "远端 sha256 格式异常：$expected" >&2; exit 1; }
[[ "$expected_size" =~ ^[0-9]+$ ]] && [[ "$expected_size" -gt 0 ]] || { echo "远端文件大小异常：$expected_size" >&2; exit 1; }

# 先下到 .part，校验通过再改名；中断后重跑会断点续传
if [[ ! -f "$DEST/$FILE" ]]; then
  part="$DEST/$FILE.part"
  cur_size=0
  [[ -f "$part" ]] && cur_size="$(stat -f %z "$part")"
  if [[ "$cur_size" -gt "$expected_size" ]]; then
    rm -f "$part"
    cur_size=0
  fi
  if [[ "$cur_size" -lt "$expected_size" ]]; then
    curl -fL --proto =https --proto-redir =https --retry 3 -C - -o "$part" "$HF_ENDPOINT/$REPO/resolve/main/$FILE"
  fi
  actual="$(shasum -a 256 "$part" | awk '{print $1}')"
  if [[ "$expected" != "$actual" ]]; then
    echo "sha256 不一致：期望 $expected，实际 $actual。删除 $part 后重新下载" >&2
    exit 1
  fi
  mv "$part" "$DEST/$FILE"
else
  actual="$(shasum -a 256 "$DEST/$FILE" | awk '{print $1}')"
  [[ "$expected" == "$actual" ]] || { echo "已有文件 sha256 不一致：$DEST/$FILE" >&2; exit 1; }
fi
echo "模型已就绪：$DEST/$FILE"
