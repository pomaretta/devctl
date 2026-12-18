#!/bin/sh
# devctl installer
#
#   curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/pomaretta/devctl/main/install.sh | sh -s -- --version v0.1.0
#   ./install.sh                 # from a clone: builds and installs that checkout (needs cargo)
#   ./install.sh --uninstall     # remove devctl (config and data are kept; --purge removes them)
#   devctl update                # later: move to the latest release
#
# Options:
#   --version TAG     release to install (default: the latest release)
#   --from-source     from a clone: build it with cargo instead of downloading a release
#   --prefix DIR      where the devctl command goes (default: ~/.local/bin)
#   --no-agents       don't install agent instructions / skills / hooks
#   --no-hooks        install agent instructions but no session hooks
#   --no-mcp          don't register the devctl MCP server with your agents
#   --no-daemon       don't load the background agent: watcher and dashboard (launchd)
#   --notify          also load the 15-minute leftover check with macOS notifications
#                     (needs `notifications = true` in ~/.config/devctl/config.toml)
#   --no-gitignore    don't add .devctl/ to your global gitignore
#   --uninstall [--purge]
#
# Everything it touches is listed at the end, with how to undo it.

set -eu

REPO="${DEVCTL_REPO:-pomaretta/devctl}"
REF="latest"
FROM_SOURCE=0
PREFIX="${HOME}/.local/bin"
AGENTS=1 HOOKS=1 MCP=1 DAEMON=1 NOTIFY=0 GITIGNORE=1 UNINSTALL=0 PURGE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --version|--ref) REF="$2"; shift 2 ;;
    --from-source) FROM_SOURCE=1; shift ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    --no-agents) AGENTS=0; HOOKS=0; MCP=0; shift ;;
    --no-mcp) MCP=0; shift ;;
    --no-hooks) HOOKS=0; shift ;;
    --no-daemon) DAEMON=0; shift ;;
    --notify) NOTIFY=1; shift ;;
    --no-gitignore) GITIGNORE=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    -h|--help) sed -n '2,22p' "$0" 2>/dev/null || true; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

# ---------------------------------------------------------------- output
if [ -t 1 ]; then B="$(printf '\033[1m')"; D="$(printf '\033[2m')"; G="$(printf '\033[32m')"; Y="$(printf '\033[33m')"; R="$(printf '\033[31m')"; N="$(printf '\033[0m')"
else B=""; D=""; G=""; Y=""; R=""; N=""; fi
say()  { printf '%s\n' "$*"; }
step() { printf '%s›%s %s\n' "$B" "$N" "$*"; }
ok()   { printf '  %s✓%s %s\n' "$G" "$N" "$*"; }
warn() { printf '  %s!%s %s\n' "$Y" "$N" "$*"; }
die()  { printf '%s✗ %s%s\n' "$R" "$*" "$N" >&2; exit 1; }

XDG_CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
XDG_DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
SHARE="$XDG_DATA/devctl"
CONFIG="$XDG_CONFIG/devctl"
LA="$HOME/Library/LaunchAgents"
UID_="$(id -u)"

banner() {
  printf '\n  %s›%s%s●%s %sdevctl%s  %severy local service has an owner%s\n\n' "$B" "$N" "$G" "$N" "$B" "$N" "$D" "$N"
}

# ---------------------------------------------------------------- uninstall
# The JSON / TOML / markdown edits are done by devctl itself (`devctl _install …`),
# so the installer needs nothing but a POSIX shell, curl (or wget) and tar.
DEVCTL_BIN="$PREFIX/devctl"
helper() { if [ -x "$DEVCTL_BIN" ]; then "$DEVCTL_BIN" _install "$@"; fi; }

unhook_claude() {
  settings="$HOME/.claude/settings.json"
  [ -f "$settings" ] || return 0
  helper claude-hooks remove "$settings"
}

strip_block() {   # remove the devctl block from an instructions file
  [ -f "$1" ] || return 0
  helper strip-block "$1"
}

mcp_json() {   # mcp_json FILE add|remove [COMMAND]: the devctl entry under "mcpServers"
  helper mcp-json "$2" "$1" "${3:-}"
}

mcp_codex() {   # mcp_codex add|remove [COMMAND]: a marked block in ~/.codex/config.toml
  f="$HOME/.codex/config.toml"
  [ "$1" = add ] || [ -f "$f" ] || return 0
  helper mcp-codex "$1" "$f" "${2:-}"
}

mcp_claude() {   # mcp_claude add|remove [COMMAND]: user-scope server in Claude Code
  if command -v claude >/dev/null 2>&1; then
    claude mcp remove --scope user devctl >/dev/null 2>&1 || true
    [ "$1" = add ] && claude mcp add --scope user devctl -- "$2" mcp >/dev/null 2>&1 && return 0
    [ "$1" = add ] || return 0
  fi
  mcp_json "$HOME/.claude.json" "$@"
}

if [ "$UNINSTALL" = 1 ]; then
  banner
  step "Removing devctl"
  for l in local.devctl.daemon local.devctl.ui local.devctl.notify; do
    if [ -f "$LA/$l.plist" ]; then
      launchctl bootout "gui/$UID_" "$LA/$l.plist" 2>/dev/null || true
      rm -f "$LA/$l.plist"; ok "launchd agent $l removed"
    fi
  done
  docker rm -f devctl-ui >/dev/null 2>&1 || true
  [ -x "$DEVCTL_BIN" ] || warn "$DEVCTL_BIN not found: agent settings that mention devctl are left as they are"
  rm -rf "$HOME/.claude/skills/devctl" "$HOME/.claude/skills/devctl-setup"
  unhook_claude && ok "Claude Code skills and hooks removed"
  mcp_claude remove; mcp_codex remove
  for f in "$HOME/.gemini/settings.json" "$HOME/.kiro/settings/mcp.json" "$HOME/.cursor/mcp.json"; do mcp_json "$f" remove; done
  ok "MCP server unregistered (Claude Code, Codex, Gemini, Kiro, Cursor)"
  strip_block "$HOME/.codex/AGENTS.md"
  strip_block "$HOME/.gemini/GEMINI.md"
  rm -f "$HOME/.kiro/steering/devctl.md"
  ok "agent instructions removed (Codex, Gemini, Kiro)"
  rm -rf "$SHARE/agents" "$SHARE/version"
  rm -f "$PREFIX/devctl" && ok "removed $PREFIX/devctl"
  if [ "$PURGE" = 1 ]; then
    rm -rf "$CONFIG" "$SHARE" "${XDG_STATE_HOME:-$HOME/.local/state}/devctl" "$HOME/.cache/devctl"
    ok "config, data and state removed"
  else
    say "  ${D}kept: $CONFIG (config), $SHARE (notes), ~/.local/state/devctl (state). --purge removes them.${N}"
  fi
  say "  ${D}your global gitignore keeps its .devctl/ lines; remove them by hand if you like.${N}"
  exit 0
fi

# ---------------------------------------------------------------- checks
banner
step "Checking your machine"
OS="$(uname -s)"
[ "$OS" = Darwin ] || warn "devctl is built for macOS + OrbStack; on $OS the domain features won't work yet"
ARCH="$(uname -m)"
case "$OS/$ARCH" in
  Darwin/arm64) TARGET=aarch64-apple-darwin ;;
  Darwin/x86_64) TARGET=x86_64-apple-darwin ;;
  Linux/x86_64|Linux/amd64) TARGET=x86_64-unknown-linux-musl ;;
  Linux/aarch64|Linux/arm64) TARGET=aarch64-unknown-linux-musl ;;
  *) TARGET="" ;;
esac
ok "platform $OS/$ARCH${TARGET:+ ($TARGET)}"
if command -v docker >/dev/null 2>&1; then
  if docker info 2>/dev/null | grep -qi orbstack; then ok "docker (OrbStack)"
  else warn "docker found, but not OrbStack: <name>.local domains need OrbStack (https://orbstack.dev)"; fi
else
  warn "no docker: process monitoring works, services and domains need OrbStack (https://orbstack.dev)"
fi
command -v git >/dev/null 2>&1 || warn "no git: worktree detection needs it"

# ---------------------------------------------------------------- source
step "Getting devctl"
SRC="" BIN="" HERE=""
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
# run as a file (./install.sh), not piped (curl | sh, where $0 is the shell)
[ -f "$0" ] && [ "$(basename "$0")" = install.sh ] && HERE="$(cd "$(dirname "$0")" && pwd)"
fetch() {   # fetch URL FILE
  if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 2 "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then wget -qO "$2" "$1"
  else die "curl or wget is required"; fi
}
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
  else shasum -a 256 "$1" | awk '{print $1}'; fi
}
if [ -n "$HERE" ] && [ -f "$HERE/Cargo.toml" ] && [ -d "$HERE/agents" ] && { [ "$FROM_SOURCE" = 1 ] || [ "$REF" = latest ]; } && [ -z "${DEVCTL_TARBALL:-}" ]; then
  # a clone: build that checkout
  command -v cargo >/dev/null 2>&1 || die "building from this checkout needs cargo (https://rustup.rs), or run: curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh"
  say "  ${D}cargo build --release (in $HERE)${N}"
  ( cd "$HERE" && cargo build --release --quiet ) || die "cargo build failed"
  SRC="$HERE"; BIN="$HERE/target/release/devctl"
  ok "built from this checkout: $SRC"
else
  [ "$FROM_SOURCE" = 0 ] || die "--from-source needs a clone of the repository"
  [ -n "$TARGET" ] || [ -n "${DEVCTL_TARBALL:-}" ] || die "no release is built for $OS/$ARCH: build from a clone with cargo (./install.sh)"
  ASSET="devctl-$TARGET.tar.gz"
  if [ -n "${DEVCTL_TARBALL:-}" ]; then URL="$DEVCTL_TARBALL"
  elif [ "$REF" = latest ]; then URL="https://github.com/$REPO/releases/latest/download/$ASSET"
  else case "$REF" in v*) ;; *) REF="v$REF" ;; esac; URL="https://github.com/$REPO/releases/download/$REF/$ASSET"; fi
  fetch "$URL" "$TMP/devctl.tgz" || die "download failed: $URL (is there a release for $TARGET?)"
  if [ -z "${DEVCTL_TARBALL:-}" ]; then
    if fetch "$URL.sha256" "$TMP/devctl.sha256" 2>/dev/null; then
      want="$(awk '{print $1}' "$TMP/devctl.sha256")"; got="$(sha256 "$TMP/devctl.tgz")"
      [ "$want" = "$got" ] || die "checksum mismatch for $ASSET: expected $want, got $got"
      ok "checksum verified"
    else
      warn "no checksum published for $ASSET: not verified"
    fi
  fi
  mkdir -p "$TMP/x"; tar -xzf "$TMP/devctl.tgz" -C "$TMP/x"
  SRC="$(find "$TMP/x" -mindepth 1 -maxdepth 1 -type d | head -1)"
  [ -n "$SRC" ] && [ -f "$SRC/devctl" ] || die "the archive has no devctl binary ($URL)"
  BIN="$SRC/devctl"
  ok "downloaded $REPO ${REF} ($TARGET)"
fi

# ---------------------------------------------------------------- install
step "Installing"
mkdir -p "$PREFIX" "$SHARE" "$CONFIG/projects" "$HOME/.cache/devctl"
rm -f "$PREFIX/devctl.new"; cp "$BIN" "$PREFIX/devctl.new"; chmod 755 "$PREFIX/devctl.new"
mv -f "$PREFIX/devctl.new" "$PREFIX/devctl"   # atomic: a running devctl (the watcher) keeps working
VERSION="$("$PREFIX/devctl" --version 2>/dev/null | awk '{print $NF}')"
printf '%s\n' "$VERSION" > "$SHARE/version"
ok "devctl $VERSION → $PREFIX/devctl"
rm -rf "$SHARE/agents"; cp -R "$SRC/agents" "$SHARE/agents"
ok "agent instructions → $SHARE/agents"
if [ ! -f "$CONFIG/config.toml" ]; then
  cp "$SRC/examples/config.toml" "$CONFIG/config.toml"; ok "config → $CONFIG/config.toml"
else
  ok "config kept: $CONFIG/config.toml"
fi

if [ "$GITIGNORE" = 1 ] && command -v git >/dev/null 2>&1; then
  GI="$(git config --global --get core.excludesFile 2>/dev/null || true)"
  case "$GI" in "~/"*) GI="$HOME/${GI#\~/}" ;; esac
  [ -n "$GI" ] || GI="$XDG_CONFIG/git/ignore"
  mkdir -p "$(dirname "$GI")"; touch "$GI"
  if ! grep -qx '.devctl/' "$GI"; then
    printf '# devctl: local dev config, never committed\n.devctl/\n.devctl.toml\n' >> "$GI"
    ok "global gitignore: .devctl/ added to $GI"
  else
    ok "global gitignore already ignores .devctl/ ($GI)"
  fi
fi

# ---------------------------------------------------------------- agents
add_block() {   # add or refresh the devctl block in an agent's global instructions file
  helper add-block "$1" "$SHARE/agents/AGENTS.md"
}

if [ "$AGENTS" = 1 ]; then
  step "Coding agents"
  found=0
  if [ -d "$HOME/.claude" ]; then
    found=1
    mkdir -p "$HOME/.claude/skills"
    for s in devctl devctl-setup; do
      rm -rf "$HOME/.claude/skills/$s"; cp -R "$SHARE/agents/skills/$s" "$HOME/.claude/skills/$s"
    done
    ok "Claude Code: skills devctl, devctl-setup"
    if [ "$HOOKS" = 1 ]; then
      settings="$HOME/.claude/settings.json"
      [ -f "$settings" ] || echo '{}' > "$settings"
      cp "$settings" "$settings.bak-devctl"
      helper claude-hooks add "$settings" "$PREFIX/devctl"
      ok "Claude Code: session hooks (backup: $settings.bak-devctl)"
    fi
  fi
  if [ -d "$HOME/.codex" ]; then found=1; add_block "$HOME/.codex/AGENTS.md"; ok "Codex: ~/.codex/AGENTS.md"; fi
  if [ -d "$HOME/.gemini" ]; then found=1; add_block "$HOME/.gemini/GEMINI.md"; ok "Gemini CLI: ~/.gemini/GEMINI.md"; fi
  if [ -d "$HOME/.kiro" ]; then
    found=1; mkdir -p "$HOME/.kiro/steering"
    { printf -- '---\ninclusion: always\n---\n\n'; cat "$SHARE/agents/AGENTS.md"; } > "$HOME/.kiro/steering/devctl.md"
    ok "Kiro: ~/.kiro/steering/devctl.md"
  fi
  if [ "$MCP" = 1 ]; then
    reg=""
    [ -d "$HOME/.claude" ] && { mcp_claude add "$PREFIX/devctl"; reg="$reg Claude-Code"; }
    [ -d "$HOME/.codex" ] && { mcp_codex add "$PREFIX/devctl"; reg="$reg Codex"; }
    [ -d "$HOME/.gemini" ] && { mcp_json "$HOME/.gemini/settings.json" add "$PREFIX/devctl"; reg="$reg Gemini"; }
    [ -d "$HOME/.kiro" ] && { mcp_json "$HOME/.kiro/settings/mcp.json" add "$PREFIX/devctl"; reg="$reg Kiro"; }
    [ -d "$HOME/.cursor" ] && { found=1; mcp_json "$HOME/.cursor/mcp.json" add "$PREFIX/devctl"; reg="$reg Cursor"; }
    [ -n "$reg" ] && ok "MCP server \`devctl mcp\` registered:$(printf '%s' "$reg" | sed 's/ /, /g; s/^, / /; s/-/ /g')"
  fi
  [ "$found" = 1 ] || warn "no known agent found"
  say "  ${D}any other agent: add the MCP server \`$PREFIX/devctl mcp\`, or point it at $SHARE/agents/AGENTS.md${N}"
fi

# ---------------------------------------------------------------- launchd
if [ "$OS" = Darwin ] && [ "$DAEMON" = 1 ]; then
  step "Background agents (launchd)"
  mkdir -p "$LA"
  PATHS="$PREFIX:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
  plist() {   # label, args xml, schedule xml
    cat > "$LA/$1.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$1</string>
  <key>ProgramArguments</key><array><string>$PREFIX/devctl</string>$2</array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>$PATHS</string></dict>
  $3
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>$HOME/.cache/devctl/$1.log</string>
  <key>StandardErrorPath</key><string>$HOME/.cache/devctl/$1.log</string>
</dict></plist>
EOF
    launchctl bootout "gui/$UID_" "$LA/$1.plist" 2>/dev/null || true
    launchctl bootstrap "gui/$UID_" "$LA/$1.plist"
  }
  # the daemon serves the dashboard now: an older separate dashboard agent goes away first
  if [ -f "$LA/local.devctl.ui.plist" ]; then
    launchctl bootout "gui/$UID_" "$LA/local.devctl.ui.plist" 2>/dev/null || true
    rm -f "$LA/local.devctl.ui.plist"
  fi
  plist local.devctl.daemon "<string>daemon</string>" "<key>KeepAlive</key><true/>"
  ok "watcher and dashboard: records who starts what, releases unused domains, serves http://devctl.local (local.devctl.daemon)"
  if [ "$NOTIFY" = 1 ]; then
    plist local.devctl.notify "<string>notify</string>" "<key>StartInterval</key><integer>900</integer>"
    ok "leftover check every 15 min, with a notification (local.devctl.notify; needs notifications = true)"
  elif [ -f "$LA/local.devctl.notify.plist" ]; then
    launchctl bootout "gui/$UID_" "$LA/local.devctl.notify.plist" 2>/dev/null || true
    rm -f "$LA/local.devctl.notify.plist"
    ok "15-minute notification check removed (reinstall with --notify to keep it)"
  fi
fi

# ---------------------------------------------------------------- done
case ":$PATH:" in *":$PREFIX:"*) ;; *) warn "$PREFIX is not on your PATH: add  export PATH=\"$PREFIX:\$PATH\"  to your shell profile" ;; esac
say ""
say "${G}${B}devctl $VERSION is installed.${N}"
say ""
say "  http://devctl.local  the dashboard (served by the background daemon)"
say "  devctl ls            what's running and who owns it"
say "  devctl help          every command"
say "  devctl update        move to the latest release"
say ""
say "  In a repo, ask your coding agent to ${B}set up devctl for this project${N}."
say "  Remove it: curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh -s -- --uninstall"
