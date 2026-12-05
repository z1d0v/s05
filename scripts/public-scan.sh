#!/usr/bin/env bash
# Public repository hygiene and forbidden-pattern scanner.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

fail=0

# 1. File size hygiene:
#    - Rust production code (non-test lines before `#[cfg(test)]` in crates/*/src/):
#      warn above 500 lines, fail above 800 lines. Inline tests are never penalized.
#    - Shell and Python scripts in scripts/ stay <= 500 lines.
while IFS= read -r -d '' file; do
  prod_lines="$(awk '/^#\[cfg\(test\)\]/{exit} {count++} END{print count+0}' "$file")"
  if (( prod_lines > 800 )); then
    echo "public-scan: Rust module exceeds 800 non-test line cap ($prod_lines lines): $file" >&2
    fail=1
  elif (( prod_lines > 500 )); then
    echo "public-scan: warning: Rust module exceeds 500 non-test lines ($prod_lines lines): $file" >&2
  fi
done < <(find crates -path 'crates/*/src/*' -type f -name '*.rs' -print0)

while IFS= read -r -d '' file; do
  lines="$(wc -l < "$file")"
  if (( lines > 500 )); then
    echo "public-scan: script exceeds 500-line cap ($lines lines): $file" >&2
    fail=1
  fi
done < <(find scripts -path 'scripts/.cache' -prune -o -path 'scripts/.tools' -prune -o -type f \( -name '*.sh' -o -name '*.py' \) -print0)

# 2. Single-owner checks across Rust sources.
check_owner() {
  local needle="$1" owner="$2"
  while IFS= read -r match; do
    [[ -z "$match" ]] && continue
    if [[ "$match" != "$owner" ]]; then
      echo "public-scan: '$needle' defined in $match; owner is $owner" >&2
      fail=1
    fi
  done < <(grep -rnE "$needle" crates/ --include='*.rs' -l || true)
}
check_owner 'pub enum FieldKind' 'crates/sc-core/src/field_gate.rs'
check_owner 'pub fn same_text_within' 'crates/sc-core/src/identity.rs'
check_owner 'pub enum Theme\b' 'crates/sc-core/src/theme.rs'
check_owner 'pub enum OverlayKind' 'crates/sc-ui/src/overlay.rs'

# 3. Forbidden patterns in Rust code.
if grep -rnE '\b(println|eprintln)!' crates/sc-ui/src crates/sc-core/src --include='*.rs' 2>/dev/null; then
  echo "public-scan: println!/eprintln! forbidden in sc-ui / sc-core" >&2
  fail=1
fi
if grep -rn 'force_v2' crates/ --include='*.rs' 2>/dev/null; then
  echo "public-scan: force_v2 is forbidden" >&2
  fail=1
fi

# 4. No swarm delete outside explicit delete_message_everywhere.
if grep -rnE --exclude-dir='.cache' --exclude-dir='.build' --exclude-dir='.local' 'delete_all_messages|delete_from_swarm' crates/ native/ --include='*.rs' --include='*.cpp' --include='*.hpp' 2>/dev/null; then
  echo "public-scan: automatic swarm delete is forbidden" >&2
  fail=1
fi

# 5. Public hygiene: no real emails (except z1d0v noreply), no local home paths,
#    no internal agent/AI wording in public docs.
PUBLIC_DOCS=()
for doc in README.md CHANGELOG.md CONTRIBUTING.md SECURITY.md LICENSE NOTICE; do
  [[ -f "$doc" ]] && PUBLIC_DOCS+=("$doc")
done
if grep -rnE --exclude-dir='.cache' --exclude-dir='.tools' '/home/[a-zA-Z0-9._-]+' "${PUBLIC_DOCS[@]}" docs/ crates/ scripts/ .github/ 2>/dev/null; then
  echo "public-scan: absolute /home/<user> path found in public files" >&2
  fail=1
fi
if grep -rnE --exclude-dir='.cache' --exclude-dir='.tools' '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}' "${PUBLIC_DOCS[@]}" docs/ crates/ scripts/ .github/ 2>/dev/null \
  | grep -v 'users.noreply.github.com'; then
  echo "public-scan: email address found in public files" >&2
  fail=1
fi
if grep -rniE '\b(claude|grok|gemini|copilot|ai agent|coding agent|subagent)\b' "${PUBLIC_DOCS[@]}" docs/ 2>/dev/null; then
  echo "public-scan: agent/AI wording found in public documentation" >&2
  fail=1
fi

# 6. No real Session Account IDs (66-hex 05...) in public docs.
if grep -rnE '\b05[0-9a-f]{64}\b' "${PUBLIC_DOCS[@]}" docs/ 2>/dev/null; then
  echo "public-scan: full Session Account ID found in public docs" >&2
  fail=1
fi

if [[ "$fail" -ne 0 ]]; then
  exit 1
fi
echo "public-scan: ok"
