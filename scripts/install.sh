#!/bin/sh
# taskmgr-tui 安装脚本（Linux / WSL）：sh install.sh [--version vX.Y.Z]
set -eu

REPO="LeonardoTan19/taskmgr-tui"
BIN="taskmgr-tui"
VERSION="${TASKMGR_TUI_VERSION:-}"
INSTALL_DIR="${TASKMGR_TUI_INSTALL_DIR:-${HOME}/.local/bin}"

usage() {
  cat <<'EOF'
用法: install.sh [--version <vX.Y.Z>]

环境变量:
  TASKMGR_TUI_VERSION       指定版本，默认使用最新 Release
  TASKMGR_TUI_INSTALL_DIR   安装目录，默认 ~/.local/bin
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version|-v)
      if [ "$#" -lt 2 ]; then
        echo "错误：--version 需要版本号，例如 --version v0.1.0" >&2
        exit 1
      fi
      VERSION="$2"
      shift 2
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      echo "错误：未知参数 $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "错误：缺少依赖 $1" >&2
    exit 1
  }
}

need curl
need tar
need grep
need sed
need uname
need mktemp

if [ -z "${HOME:-}" ]; then
  echo "错误：HOME 未设置" >&2
  exit 1
fi

case "$(uname -s)" in
  Linux) ;;
  *)
    echo "错误：本脚本仅支持 Linux（WSL 可用）" >&2
    exit 1
    ;;
esac

if [ -z "$VERSION" ]; then
  echo "查询最新 Release ..."
  VERSION=$(
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 \
      "https://api.github.com/repos/${REPO}/releases/latest" |
      sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' |
      head -n 1
  )
  if [ -z "$VERSION" ]; then
    echo "错误：无法获取最新版本（可能触发了 GitHub API 限流），请用 --version 指定，例如 --version v0.1.0" >&2
    exit 1
  fi
fi

case "$VERSION" in
  v*) ;;
  *) VERSION="v${VERSION}" ;;
esac

arch="$(uname -m)"
case "$arch" in
  x86_64|amd64) arch="x86_64" ;;
  aarch64|arm64) arch="aarch64" ;;
  *)
    echo "错误：不支持的架构 ${arch}" >&2
    exit 1
    ;;
esac

libc="gnu"
if ldd --version 2>&1 | grep -qi musl; then
  libc="musl"
elif ls /lib/ld-musl-*.so.1 >/dev/null 2>&1; then
  libc="musl"
fi

if [ "$arch" = "aarch64" ]; then
  if [ "$libc" = "musl" ]; then
    echo "错误：暂未提供 aarch64 musl 构建，请使用 glibc 发行版或从源码构建。" >&2
    exit 1
  fi
  target="aarch64-unknown-linux-gnu"
elif [ "$libc" = "musl" ]; then
  target="x86_64-unknown-linux-musl"
else
  target="x86_64-unknown-linux-gnu"
fi

archive="${BIN}-${VERSION}-${target}.tar.gz"
# 校验文件以压缩包基名命名（不含 .tar.gz），与 release 工作流生成的一致
checksum_file="${BIN}-${VERSION}-${target}.sha256"
base_url="https://github.com/${REPO}/releases/download/${VERSION}"

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

echo "下载 ${archive} ..."
curl --proto '=https' --tlsv1.2 -fL --retry 3 --retry-delay 2 \
  -o "${tmpdir}/${archive}" "${base_url}/${archive}"
curl --proto '=https' --tlsv1.2 -fL --retry 3 --retry-delay 2 \
  -o "${tmpdir}/${checksum_file}" "${base_url}/${checksum_file}"

echo "校验 SHA256 ..."
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmpdir" && sha256sum -c "${checksum_file}")
elif command -v shasum >/dev/null 2>&1; then
  expected=$(sed -n 's/^\([0-9a-fA-F]\{64\}\).*/\1/p' "${tmpdir}/${checksum_file}" | head -n 1)
  actual=$(shasum -a 256 "${tmpdir}/${archive}" | sed -n 's/^\([0-9a-fA-F]\{64\}\).*/\1/p')
  if [ "$expected" != "$actual" ]; then
    echo "错误：SHA256 校验失败" >&2
    exit 1
  fi
else
  echo "警告：未找到 sha256sum 或 shasum，跳过校验" >&2
fi

tar -xzf "${tmpdir}/${archive}" -C "$tmpdir"
if [ ! -f "${tmpdir}/${BIN}" ]; then
  echo "错误：压缩包中未找到 ${BIN}" >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
rm -f "${INSTALL_DIR}/${BIN}"
if command -v install >/dev/null 2>&1; then
  install -m 755 "${tmpdir}/${BIN}" "${INSTALL_DIR}/${BIN}"
else
  cp "${tmpdir}/${BIN}" "${INSTALL_DIR}/${BIN}"
  chmod 755 "${INSTALL_DIR}/${BIN}"
fi

echo "已安装 ${BIN} ${VERSION} 到 ${INSTALL_DIR}/${BIN}"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo
    echo "提示：${INSTALL_DIR} 不在 PATH 中。可将下面一行加入 ~/.profile 或 ~/.bashrc："
    printf '  export PATH="%s:$PATH"\n' "$INSTALL_DIR"
    ;;
esac
