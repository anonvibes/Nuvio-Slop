#!/usr/bin/env bash
# Writes config_values.blood from ../local.properties, then the environment. Prints no values.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
props=${NUVIO_LOCAL_PROPERTIES:-$root/local.properties}
value() {
  local v=""
  if [ -f "$props" ]; then
    v=$(grep -E "^[[:space:]]*$1[[:space:]]*[=:]" "$props" | head -1 | sed -E "s/^[^=:]*[=:][[:space:]]*//; s/\r$//; s/\\\\([:=])/\1/g") || true
  fi
  [ -n "$v" ] || v=${!1:-}
  v=${v//\\/\\\\}; v=${v//\"/\\\"}; v=${v//\$/\\\$}
  printf '%s' "$v"
}
version=$(grep -E '^MARKETING_VERSION=' "$root/version/Version.xcconfig" | cut -d= -f2 | tr -d '\r')
desktop="$root/version/DesktopVersion.properties"
desktop_name=$(value NUVIO_DESKTOP_VERSION_NAME); [ -n "$desktop_name" ] || desktop_name=$(grep -E '^VERSION_NAME=' "$desktop" | cut -d= -f2 | tr -d '\r')
desktop_code=$(value NUVIO_DESKTOP_VERSION_CODE); [ -n "$desktop_code" ] || desktop_code=$(grep -E '^VERSION_CODE=' "$desktop" | cut -d= -f2 | tr -d '\r')
{
  echo 'namespace nuvio.core'
  echo
  echo '// Written by gen_config.sh. Holds keys: do not commit.'
  echo
  echo "pub const SUPABASE_URL: str = \"$(value NUVIO_SUPABASE_URL)\""
  echo "pub const SUPABASE_ANON_KEY: str = \"$(value NUVIO_SUPABASE_ANON_KEY)\""
  echo "pub const SUPABASE_FALLBACK_URL: str = \"$(value NUVIO_SUPABASE_FALLBACK_URL)\""
  echo "pub const TMDB_API_KEY: str = \"$(value TMDB_API_KEY)\""
  echo "pub const SIMKL_CLIENT_ID: str = \"$(value SIMKL_CLIENT_ID)\""
  echo "pub const SIMKL_APP_NAME: str = \"$(value SIMKL_APP_NAME)\""
  echo "pub const MDBLIST_CLIENT_ID: str = \"$(value MDBLIST_CLIENT_ID)\""
  echo "pub const INTRODB_API_URL: str = \"$(value INTRODB_API_URL)\""
  echo "pub const PREMIUMIZE_CLIENT_ID: str = \"$(value PREMIUMIZE_CLIENT_ID)\""
  echo "pub const DISCORD_CLIENT_ID: str = \"$(value NUVIO_DISCORD_CLIENT_ID)\""
  echo "pub const CONTRIBUTIONS_URL: str = \"$(value CONTRIBUTIONS_URL)\""
  echo "pub const SUPPORTERS_WALL_URL: str = \"$(value SUPPORTERS_WALL_URL)\""
  echo "pub const DONATE_URL: str = \"$(value DONATIONS_DONATE_URL)\""
  echo "pub const VERSION_NAME: str = \"$version\""
  echo "pub const DESKTOP_VERSION_NAME: str = \"$desktop_name\""
  echo "pub const DESKTOP_VERSION_CODE: i32 = ${desktop_code}i32"
} > "$here/config_values.blood"
echo "config written"
