#!/usr/bin/env bash
# Sign in to OpenVPN on Windows using credentials from Bitwarden CLI (in WSL).
#
# Run in WSL. Needs: bw, jq, powershell.exe, OpenVPN GUI install.
# Nothing machine-specific lives in this script. Settings come from env vars or from the
# local file ${BW_VPN_CONFIG:-~/.config/bw-vpn/config} (shell syntax, KEY=value; env wins), e.g.:
#   BW_VPN_ITEM="my vpn login"
#   VPN_PROFILE="work"
#   BW_VPN_TOTP=0
#
#   BW_VPN_ITEM   Bitwarden item name or id holding the VPN login   (required)
#   VPN_PROFILE   Profile name in %USERPROFILE%\OpenVPN\config, e.g. work (required, without .ovpn)
#   BW_VPN_EMAIL  Bitwarden account email, saves typing at login (optional)
#   BW_VPN_KEEP_LOGIN 1 = only `bw lock` on exit instead of `bw logout`, default 0
#   BW_VPN_TOTP   1 = append `bw get totp` to the password; static = profile uses `static-challenge`
#                 (sends SCRV1:<b64 password>:<b64 otp>); default 0 (no OTP)
#   OPENVPN_EXE   Windows openvpn.exe, default C:\Program Files\OpenVPN\bin\openvpn.exe
#
# Modes:  --check   only verify Bitwarden returns username/password (prints lengths, no secrets)
#         (default) start openvpn.exe elevated (UAC prompt) and answer its credential prompts
#                   over the local management interface (random port, or BW_VPN_MGMT_PORT; password-protected)
#
# Credentials are never written to disk: WSL -> powershell stdin -> management socket.
# After CONNECTED the script exits and the Bitwarden session is wiped; openvpn keeps the
# credentials in memory for reconnects. If the server needs fresh credentials (no pushed
# auth token), openvpn exits (--auth-retry none): just run this script again.

set -euo pipefail

config="${BW_VPN_CONFIG:-$HOME/.config/bw-vpn/config}"
if [[ -f "$config" ]]; then
  # Load file values only for variables not already set in the environment.
  while IFS='=' read -r k v; do
    [[ "$k" =~ ^(BW_VPN_ITEM|VPN_PROFILE|BW_VPN_TOTP|BW_VPN_EMAIL|BW_VPN_KEEP_LOGIN|BW_VPN_MGMT_PORT|OPENVPN_EXE)$ ]] || continue
    v="${v%\"}"; v="${v#\"}"
    [[ -n "${!k:-}" ]] || export "$k=$v"
  done < "$config"
fi

: "${BW_VPN_ITEM:?set BW_VPN_ITEM}"
: "${VPN_PROFILE:?set VPN_PROFILE}"
BW_VPN_TOTP="${BW_VPN_TOTP:-0}"
BW_VPN_KEEP_LOGIN="${BW_VPN_KEEP_LOGIN:-0}"
BW_VPN_MGMT_PORT="${BW_VPN_MGMT_PORT:-$((RANDOM % 16384 + 49152))}"
OPENVPN_EXE="${OPENVPN_EXE:-C:\\Program Files\\OpenVPN\\bin\\openvpn.exe}"
mode="${1:-run}"

# WSL may not have the Windows directories on PATH (appendWindowsPath=false, custom PATH).
ps_dir="/mnt/c/Windows/System32/WindowsPowerShell/v1.0"
if ! command -v powershell.exe >/dev/null && [[ -x "$ps_dir/powershell.exe" ]]; then
  PATH="$PATH:$ps_dir"
fi

for c in bw jq powershell.exe wslpath iconv base64; do
  command -v "$c" >/dev/null || { echo "missing: $c" >&2; exit 1; }
done

# --- authenticate Bitwarden for this run only ---
# An inherited BW_SESSION is ignored on purpose: the script asks for the master password
# (plus two-step login if enabled) itself, and the key never outlives the script.
unset BW_SESSION
mgmt_pw_wsl=""
cleanup() {
  [[ -z "$mgmt_pw_wsl" ]] || rm -f "$mgmt_pw_wsl" || true
  if [[ "$BW_VPN_KEEP_LOGIN" == 1 ]]; then
    bw lock >/dev/null 2>&1 || true
  else
    bw logout >/dev/null 2>&1 || true   # also wipes the local vault cache
  fi
}
trap cleanup EXIT
case "$(bw status | jq -r .status)" in
  unauthenticated) BW_SESSION="$(bw login ${BW_VPN_EMAIL:+"$BW_VPN_EMAIL"} --raw)" ;;
  *)               BW_SESSION="$(bw unlock --raw)" ;;
esac
export BW_SESSION

user="$(bw get username "$BW_VPN_ITEM")"
pass="$(bw get password "$BW_VPN_ITEM")"
case "$BW_VPN_TOTP" in
  1)      pass="${pass}$(bw get totp "$BW_VPN_ITEM")" ;;
  static) # profile has `static-challenge`: openvpn expects SCRV1:<b64 password>:<b64 otp>
          otp="$(bw get totp "$BW_VPN_ITEM")"
          pass="SCRV1:$(printf %s "$pass" | base64 -w0):$(printf %s "$otp" | base64 -w0)"
          unset otp ;;
esac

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

# --- management interface hardening ---
# Random port per run, plus a random management password (not a Bitwarden secret) in a
# short-lived 0600 file that openvpn reads at startup. The client below only sends
# credentials after checking the listener is the openvpn.exe this script just launched.
mgmt_pw="$(head -c 24 /dev/urandom | base64 | tr -d '=+/\n')"
mgmt_pw_win="$win_tmp\\bw-vpn-mgmt-$$.txt"
mgmt_pw_wsl="$(wslpath -u "$mgmt_pw_win")"
( umask 077; printf '%s\n' "$mgmt_pw" > "$mgmt_pw_wsl" )

# --- start openvpn.exe elevated ---
# -WindowStyle is ignored together with -Verb RunAs on openvpn.exe itself, so elevate a
# hidden PowerShell that runs openvpn.exe: the child inherits the hidden console.
# Bare --auth-user-pass makes profiles without it ask for credentials (via management).
# No --auth-nocache: openvpn keeps the credentials in memory so reconnects work with a
# server-pushed auth token. --auth-retry none: if re-auth is ever needed and fails,
# openvpn exits instead of stalling for a prompt nobody answers; re-run this script.
echo "Starting openvpn.exe elevated (accept the UAC prompt)…"
ps_openvpn="& '$OPENVPN_EXE' --config '$ovpn_win' --auth-user-pass --auth-retry none --management 127.0.0.1 $BW_VPN_MGMT_PORT '$mgmt_pw_win' --management-query-passwords"
enc_openvpn="$(printf '%s' "$ps_openvpn" | iconv -f UTF-8 -t UTF-16LE | base64 -w0)"
elev_pid="$(powershell.exe -NoProfile -Command "
  \$p = Start-Process -FilePath powershell.exe -Verb RunAs -WindowStyle Hidden -PassThru -ArgumentList @(
    '-NoProfile','-WindowStyle','Hidden','-EncodedCommand','$enc_openvpn')
  Write-Output \$p.Id" | tr -d '\r')"
[[ "$elev_pid" =~ ^[0-9]+$ ]] || { echo "could not start elevated openvpn" >&2; exit 1; }

read -r -d '' ps_client <<'PS' || true
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$port = [int][Console]::In.ReadLine()
$mgmtPw = [Console]::In.ReadLine()
$elevPid = [int][Console]::In.ReadLine()
$user = [Console]::In.ReadLine()
$pass = [Console]::In.ReadLine()
function Esc($s) { $s.Replace('\', '\\').Replace('"', '\"') }

# Nothing secret is sent until the listener's owner is verified (below): it must be
# openvpn.exe whose parent is the PowerShell we elevated. A squatter fails that check.
$client = $null
for ($i = 0; $i -lt 240 -and -not $client; $i++) {
  try { $client = New-Object Net.Sockets.TcpClient('127.0.0.1', $port) } catch { Start-Sleep -Milliseconds 500 }
}
if (-not $client) { Write-Output 'could not reach the OpenVPN management port'; exit 1 }

$local = $client.Client.LocalEndPoint.Port
$ok = $false
for ($i = 0; $i -lt 20 -and -not $ok; $i++) {
  $conn = Get-NetTCPConnection -LocalPort $port -RemotePort $local -State Established -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($conn) {
    $proc = Get-CimInstance Win32_Process -Filter "ProcessId=$($conn.OwningProcess)" -ErrorAction SilentlyContinue
    if ($proc -and $proc.Name -eq 'openvpn.exe' -and $proc.ParentProcessId -eq $elevPid) { $ok = $true }
    else { break }
  }
  if (-not $ok) { Start-Sleep -Milliseconds 250 }
}
if (-not $ok) {
  $client.Close()
  Write-Output 'aborted: the management listener is not the openvpn.exe this script started'
  exit 5
}

$stream = $client.GetStream()
$reader = New-Object IO.StreamReader($stream)
$writer = New-Object IO.StreamWriter($stream)
$writer.NewLine = "`n"
$writer.AutoFlush = $true
$writer.WriteLine($mgmtPw)
$writer.WriteLine('state on')
while ($null -ne ($line = $reader.ReadLine())) {
  if ($line -like '*>PASSWORD:Need ''Auth''*') {
    $writer.WriteLine('username "Auth" "' + (Esc $user) + '"')
    $writer.WriteLine('password "Auth" "' + (Esc $pass) + '"')
  } elseif ($line -like '*>PASSWORD:Verification Failed*') {
    Write-Output 'authentication failed'; exit 2
  } elseif ($line -like '*>STATE:*') {
    Write-Output $line
    if ($line -like '*,CONNECTED,*') { exit 0 }
    if ($line -like '*,EXITING,*') { exit 3 }
  }
}
Write-Output 'management connection closed'; exit 4
PS

encoded="$(printf '%s' "$ps_client" | iconv -f UTF-8 -t UTF-16LE | base64 -w0)"
rc=0
printf '%s\n%s\n%s\n%s\n%s\n' "$BW_VPN_MGMT_PORT" "$mgmt_pw" "$elev_pid" "$user" "$pass" \
  | powershell.exe -NoProfile -EncodedCommand "$encoded" | tr -d '\r' || rc=$?
unset user pass mgmt_pw

echo "Stop with: powershell.exe -Command 'Stop-Process -Name openvpn'  (elevated)"
exit "$rc"
