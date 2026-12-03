#!/usr/bin/env bash
# Test: sign in to OpenVPN on Windows using credentials from Bitwarden CLI (in WSL).
#
# Run in WSL (NOT inside the pi sandbox). Needs: bw, jq, powershell.exe, OpenVPN GUI install.
# Nothing machine-specific lives in this script. Settings come from env vars or from the
# local file ${BW_VPN_CONFIG:-~/.config/bw-vpn/config} (shell syntax, KEY=value; env wins), e.g.:
#   BW_VPN_ITEM="my vpn login"
#   VPN_PROFILE="work"
#   BW_VPN_TOTP=0
#
#   BW_VPN_ITEM   Bitwarden item name or id holding the VPN login   (required)
#   VPN_PROFILE   Profile name in %USERPROFILE%\OpenVPN\config, e.g. work (required, without .ovpn)
#   BW_VPN_TOTP   1 = append `bw get totp` to the password (static OTP style), default 0
#   OPENVPN_EXE   Windows openvpn.exe, default C:\Program Files\OpenVPN\bin\openvpn.exe
#
# Modes:  --check   only verify Bitwarden returns username/password (prints lengths, no secrets)
#         (default) write a short-lived 0600 auth file, start openvpn.exe elevated (UAC prompt)
#
# Credentials only touch a temp file on the Windows side for a few seconds, then it is deleted.

set -euo pipefail

config="${BW_VPN_CONFIG:-$HOME/.config/bw-vpn/config}"
if [[ -f "$config" ]]; then
  # Load file values only for variables not already set in the environment.
  while IFS='=' read -r k v; do
    [[ "$k" =~ ^(BW_VPN_ITEM|VPN_PROFILE|BW_VPN_TOTP|OPENVPN_EXE)$ ]] || continue
    v="${v%\"}"; v="${v#\"}"
    [[ -n "${!k:-}" ]] || export "$k=$v"
  done < "$config"
fi

: "${BW_VPN_ITEM:?set BW_VPN_ITEM}"
: "${VPN_PROFILE:?set VPN_PROFILE}"
BW_VPN_TOTP="${BW_VPN_TOTP:-0}"
OPENVPN_EXE="${OPENVPN_EXE:-C:\\Program Files\\OpenVPN\\bin\\openvpn.exe}"
mode="${1:-run}"

for c in bw jq powershell.exe wslpath; do
  command -v "$c" >/dev/null || { echo "missing: $c" >&2; exit 1; }
done

# --- unlock Bitwarden (prompts for the master password if needed) ---
if [[ -z "${BW_SESSION:-}" ]]; then
  status="$(bw status | jq -r .status)"
  case "$status" in
    unauthenticated) BW_SESSION="$(bw login --raw)" ;;
    locked)          BW_SESSION="$(bw unlock --raw)" ;;
    unlocked)        ;;
  esac
  export BW_SESSION
fi

user="$(bw get username "$BW_VPN_ITEM")"
pass="$(bw get password "$BW_VPN_ITEM")"
if [[ "$BW_VPN_TOTP" == 1 ]]; then
  pass="${pass}$(bw get totp "$BW_VPN_ITEM")"
fi

if [[ "$mode" == "--check" ]]; then
  echo "username: ${#user} chars, password(+otp): ${#pass} chars — Bitwarden OK"
  exit 0
fi

# --- resolve Windows paths ---
win_profile_dir="$(powershell.exe -NoProfile -Command 'Write-Output "$env:USERPROFILE\OpenVPN\config"' | tr -d '\r')"
win_tmp="$(powershell.exe -NoProfile -Command 'Write-Output $env:TEMP' | tr -d '\r')"
ovpn_win="$win_profile_dir\\$VPN_PROFILE\\$VPN_PROFILE.ovpn"
[[ -f "$(wslpath -u "$ovpn_win")" ]] || ovpn_win="$win_profile_dir\\$VPN_PROFILE.ovpn"
[[ -f "$(wslpath -u "$ovpn_win")" ]] || { echo "profile not found: $ovpn_win" >&2; exit 1; }

auth_win="$win_tmp\\vpn-auth-$$.txt"
auth_wsl="$(wslpath -u "$auth_win")"
cleanup() { rm -f "$auth_wsl"; }
trap cleanup EXIT

( umask 077; printf '%s\n%s\n' "$user" "$pass" > "$auth_wsl" )
unset user pass

echo "Starting openvpn.exe elevated (accept the UAC prompt)…"
powershell.exe -NoProfile -Command "
  \$p = Start-Process -FilePath '$OPENVPN_EXE' -Verb RunAs -PassThru -ArgumentList @(
    '--config','$ovpn_win','--auth-user-pass','$auth_win','--auth-nocache');
  Write-Output \"pid \$(\$p.Id)\""

# openvpn reads the auth file at startup; give it a moment, then the trap deletes it.
sleep 10
echo "Auth file removed. Check the connection (e.g. ping an internal host)."
echo "Stop with: powershell.exe -Command 'Stop-Process -Name openvpn'  (elevated)"
