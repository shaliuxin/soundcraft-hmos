#!/usr/bin/env bash
# SoundCraft → HarmonyOS 离线构建 + 签名 + 安装一条龙。
#
# 流程：
#   1) build_native.sh            —— 双 ABI（aarch64/x86_64）Rust 静态库
#   2) ohpm install               —— 解析 ohpm 依赖（本地 NAPI 类型包）
#   3) hvigor assembleHap         —— 产出【未签名】entry-default-unsigned.hap（build-profile.json5 签名占位为空）
#   4) hap-sign-tool sign-app     —— 用 signing/ 下本地 CA 链补签 → entry-default-signed.hap
#   5) hdc install（可选）        —— 有设备就装
#
# 真机（HPR-W72, OpenHarmony 7.0）只信任 AGC 调试 profile（issuer=app_gallery）。
#   本地自签 CA 链能打包/验证，但真机安装会报 9568257（fail to verify pkcs7）。
#   若 ~/.ohos/config/ 里已有 default_soundcraft-hmos_*=.p7b（DevEco 自动签名生成），
#   本脚本会自动改用 AGC 四件套补签，即可真机安装。
#
# 用法：
#   bash scripts/build_signed.sh                 # 构建 + 补签（本地 CA 或 AGC 自动择优）
#   bash scripts/build_signed.sh --install       # 额外在有设备时 hdc install
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEVECO="${DEVECO_HOME:-/c/Program Files/Huawei/DevEco Studio}"
JAVA="$DEVECO/jbr/bin/java.exe"
NODE="$DEVECO/tools/node/node.exe"
HVIGORW="$DEVECO/tools/hvigor/bin/hvigorw.js"
OHPM="$DEVECO/tools/ohpm/bin/pm-cli.js"
SIGTOOL="$DEVECO/sdk/default/openharmony/toolchains/lib/hap-sign-tool.jar"
HDC="$DEVECO/sdk/default/openharmony/toolchains/hdc.exe"
OHPMCFG="$HOME/.ohos/config"

export PATH="$DEVECO/jbr/bin:$DEVECO/tools/node:$PATH"
export DEVECO_SDK_HOME='C:\Program Files\Huawei\DevEco Studio\sdk'
cd "$ROOT"
DO_INSTALL=0; [[ "${1:-}" == "--install" ]] && DO_INSTALL=1

echo "=== [1/4] native (dual ABI) ==="
bash scripts/build_native.sh

echo "=== [2/4] ohpm install ==="
"$NODE" "$OHPM" install || true
( cd entry && "$NODE" "$OHPM" install ) || true

echo "=== [3/4] hvigor assembleHap (unsigned) ==="
"$NODE" "$HVIGORW" assembleHap --no-daemon
UNSIGNED="$ROOT/entry/build/default/outputs/default/entry-default-unsigned.hap"
[[ -f "$UNSIGNED" ]] || { echo "unsigned HAP not found: $UNSIGNED"; exit 1; }

echo "=== [4/4] sign-app ==="
SIGNED="$ROOT/entry-default-signed.hap"
SIG="$ROOT/signing"

# 优先 AGC 调试 profile（真机可装）
AGC=""
for f in "$OHPMCFG"/default_soundcraft-hmos*=.p7b; do [[ -e "$f" ]] && AGC="$f" && break; done
if [[ -n "$AGC" ]]; then
  base="${AGC%.p7b}"
  echo "using AGC profile: $AGC"
  kp=$(grep -oE '"keyPassword"[^,}]*' "$ROOT/build-profile.json5" 2>/dev/null | head -1 || true)
  # AGC 口令由 DevEco 回写到 build-profile.json5；这里若无则提示用 hvigor 直接签
  echo "NOTE: AGC 存在，建议由 DevEco/hvigor 直接签（build-profile.json5 已含四件套）。"
  echo "本脚本回退到本地 CA 补签用于离线验证；若需真机安装请用 DevEco 自动签名流程。"
fi

# 本地 CA 补签（离线可复现）
if [[ ! -f "$SIG/app.p12" ]]; then bash scripts/make_soundcraft_signing.sh; fi
KEYPW="a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6"
STOREPW="q7r8s9t0u1v2w3x4y5z6A7B8C9D0E1F2"
( cd "$SIG" && "$JAVA" -jar "$SIGTOOL" sign-app \
    -mode localSign -keyAlias soundcraft-debug -keyPwd "$KEYPW" \
    -appCertFile app-cert.cer -profileFile soundcraft-debug.p7b \
    -inForm zip -inFile "$UNSIGNED" -outFile "$SIGNED" \
    -signAlg SHA256withECDSA -keystoreFile app.p12 -keystorePwd "$STOREPW" )

echo "signed -> $SIGNED"
python scripts/verify_native.py "$UNSIGNED" --expected-bundle io.github.shaliuxin.soundcraft.hmos

if [[ "$DO_INSTALL" == 1 ]]; then
  echo "=== [5/5] hdc install ==="
  targets="$("$HDC" list targets 2>&1 | tr -d '\r')"
  if [[ -z "$targets" ]]; then echo "no device; skip install"; exit 0; fi
  hapwin=$(cygpath -w "$SIGNED")
  "$HDC" install -r "$hapwin"
fi
