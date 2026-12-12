#!/bin/bash
# 在云端执行：解包源码与手机端静态资源，增量编译 quant-server，替换后做健康检查。
# 失败且已经换上新文件时回滚二进制与 dist-mobile。不碰 .env 与 data/。
set -euo pipefail

ROOT="${1:?missing deploy root}"
export PATH="${HOME}/.cargo/bin:${PATH}"

exec 9>/tmp/quant-deploy.lock
if ! flock -n 9; then
  echo "[deploy] 已有一次云端升级在进行，本次退出" >&2
  exit 1
fi

STAGE=/tmp/quant-deploy-src
rm -rf "$STAGE"
mkdir -p "$STAGE"
tar -xzf /tmp/quant-deploy.tgz -C "$STAGE"

test -f "$STAGE/Cargo.toml"
test -f "$STAGE/Cargo.lock"
test -d "$STAGE/crates/quant-core"
test -d "$STAGE/server/src"
test -f "$STAGE/dist-mobile/mobile.html"

SRC="$ROOT/src"
# 保留 target/（增量编译）和 src-tauri 桩（桌面端依赖 GTK，不能带上云端编译）
rsync -a --delete "$STAGE/crates/" "$SRC/crates/"
rsync -a --delete --exclude '.env' "$STAGE/server/" "$SRC/server/"
cp -f "$STAGE/Cargo.toml" "$STAGE/Cargo.lock" "$SRC/"

rm -rf "$ROOT/dist-mobile.new"
mv "$STAGE/dist-mobile" "$ROOT/dist-mobile.new"

echo "[deploy] 正在编译 quant-server（增量，jobs=1）..."
cd "$SRC"
CARGO_BUILD_JOBS=1 cargo build --release --package quant-server
BIN="$SRC/target/release/quant-server"
test -x "$BIN"

swapped=0
rollback() {
  if [ "${swapped:-0}" != 1 ]; then
    return 0
  fi
  swapped=0
  echo "[deploy] 正在回滚上一版 ..." >&2
  systemctl stop quant-server || true
  if [ -f "$ROOT/quant-server.prev" ]; then
    install -m 755 "$ROOT/quant-server.prev" "$ROOT/quant-server"
  fi
  if [ -d "$ROOT/dist-mobile.prev" ]; then
    rm -rf "$ROOT/dist-mobile"
    mv "$ROOT/dist-mobile.prev" "$ROOT/dist-mobile"
  fi
  systemctl start quant-server || true
}

on_exit() {
  local code=$?
  if [ "$code" -ne 0 ] && [ "${swapped:-0}" = 1 ]; then
    echo "[deploy] 新版本未通过健康检查，最近日志：" >&2
    journalctl -u quant-server -n 40 --no-pager >&2 || true
    rollback
  fi
}
trap on_exit EXIT

echo "[deploy] 正在替换二进制与手机端资源并重启 ..."
cp -a "$ROOT/quant-server" "$ROOT/quant-server.prev"
swapped=1
systemctl stop quant-server
install -m 755 "$BIN" "$ROOT/quant-server"
rm -rf "$ROOT/dist-mobile.prev"
if [ -d "$ROOT/dist-mobile" ]; then
  mv "$ROOT/dist-mobile" "$ROOT/dist-mobile.prev"
fi
mv "$ROOT/dist-mobile.new" "$ROOT/dist-mobile"
systemctl start quant-server

health_ok() {
  local i
  for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
    if curl -fsS --max-time 2 http://127.0.0.1:8080/api/health; then
      echo
      return 0
    fi
    sleep 1
  done
  return 1
}

if ! health_ok; then
  exit 1
fi

swapped=0
rm -rf "$STAGE" /tmp/quant-deploy.tgz
echo "[deploy] 云端服务已升级"
