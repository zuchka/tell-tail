#!/usr/bin/env bash
# Published at https://tell-tail.dev/install.sh by the website build.
# Run the download in a separate Bash even when sourced from zsh. No traps,
# functions, options or positional parameters should escape into the caller.
if /bin/bash -s <<'TELL_TAIL_INSTALL'
set -euo pipefail

fail() {
  printf 'Tell-Tail installer: %s\n' "$*" >&2
  exit 1
}

install_tell_tail() (
  local version='{{tellTailVersion}}'
  local release='{{tellTailReleaseUrl}}'
  local os arch target mac_version
  os=$(uname -s)
  arch=$(uname -m)
  case "$os" in
    Darwin)
      # Rosetta reports x86_64 even though the Mac can run the arm64 binary.
      if [[ "$arch" == x86_64 && "$(sysctl -in sysctl.proc_translated 2>/dev/null)" == 1 ]]; then
        arch=arm64
      fi
      [[ "$arch" == arm64 ]] || fail "The macOS binary requires an Apple Silicon Mac."
      mac_version=$(sw_vers -productVersion)
      [[ ${mac_version%%.*} -ge 14 ]] || fail "Tell-Tail requires macOS 14 or later."
      target=aarch64-apple-darwin
      ;;
    Linux)
      case "$arch" in
        x86_64) target=x86_64-unknown-linux-musl ;;
        aarch64|arm64) target=aarch64-unknown-linux-musl ;;
        *) fail "Unsupported Linux architecture: $arch. Use x86_64 or ARM64." ;;
      esac
      ;;
    *) fail "Unsupported operating system: $os. Use macOS or Linux." ;;
  esac

  local package="tell-tail-$version-$target"
  local archive="$package.tar.gz"
  local bin_dir="$HOME/.local/bin"
  local destination="$bin_dir/tell-tail"
  [[ ! -d "$destination" ]] || fail "$destination is a directory."
  mkdir -p "$bin_dir"
  # Stage on the destination filesystem so an upgrade ends in one atomic rename.
  local staging
  staging=$(mktemp -d "$bin_dir/.tell-tail.XXXXXXXX")
  trap 'rm -rf -- "$staging"' EXIT
  trap 'exit 1' HUP INT TERM

  local -a curl_args=(--fail --silent --show-error --location --proto '=https' --proto-redir '=https')
  printf 'Downloading Tell-Tail %s for %s…\n' "$version" "$target"
  curl "${curl_args[@]}" --output "$staging/SHA256SUMS" "$release/SHA256SUMS"
  curl "${curl_args[@]}" --output "$staging/$archive" "$release/$archive"

  local expected actual
  expected=$(awk -v name="$archive" '$2 == name {print $1}' "$staging/SHA256SUMS")
  [[ "$expected" =~ ^[0-9a-f]{64}$ ]] || fail "Missing or invalid SHA-256 for $archive."
  if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum < "$staging/$archive")
  else
    actual=$(shasum -a 256 < "$staging/$archive")
  fi
  [[ "${actual%% *}" == "$expected" ]] || fail "SHA-256 mismatch for $archive."

  tar -xzOf "$staging/$archive" "$package/tell-tail" > "$staging/tell-tail"
  chmod 755 "$staging/tell-tail"
  mv -f "$staging/tell-tail" "$destination"
  printf 'Installed Tell-Tail %s at %s\n' "$version" "$destination"
)

install_tell_tail
TELL_TAIL_INSTALL
then
  # A piped Bash cannot export into its parent. Preserve that entry point
  # and print a command that works even when the install directory is absent.
  if (return 0 2>/dev/null); then
    if [[ "$(command -v tell-tail || true)" != "$HOME/.local/bin/tell-tail" ]]; then
      export PATH="$HOME/.local/bin${PATH:+:$PATH}"
      if [[ "$(uname -s)" == Darwin ]]; then
        (
          if [[ -n "${ZSH_VERSION:-}" ]]; then
            profile="${ZDOTDIR:-$HOME}/.zshrc"
          else
            # Respect Bash's login-file precedence, including an existing .profile.
            profile="$HOME/.bash_profile"
            for file in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
              if [[ -e "$file" || -L "$file" ]]; then profile=$file; break; fi
            done
          fi
          entry='case "$PATH:" in "$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac'
          if [[ -L "$profile" || ( -e "$profile" && ( ! -f "$profile" || ! -O "$profile" || ! -w "$profile" ) ) ]]; then
            printf 'Using Tell-Tail in this terminal only. Left %s unchanged.\n' "$profile" >&2
          elif ! grep -Fqx "$entry" "$profile" 2>/dev/null; then
            printf '\n# Tell-Tail\n%s\n' "$entry" >> "$profile" &&
              printf 'Added ~/.local/bin to PATH in %s\n' "$profile"
          fi
        ) || printf 'Could not save PATH for future terminals. This terminal is ready.\n' >&2
      fi
    fi
    printf 'From your project directory, run: tell-tail .\n'
  else
    printf 'From your project directory, run: ~/.local/bin/tell-tail .\n'
  fi
else
  return 1 2>/dev/null || exit 1
fi
