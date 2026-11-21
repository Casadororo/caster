#!/bin/sh
# Builds the demo project of the README screenshots and captures what the real `caster` prints in it.
# `cargo xtask screenshots` runs it; the SVG images are drawn from the captures.
#
# The project is `acme-api`, a small billing API: six planned slices at every stage of the loop, driven by the
# same commands (and, for the lane launch, the same hook events) that a Claude Code team produces. It lives in
# a new directory with every home and data location inside it: HOME and USERPROFILE, APPDATA and LOCALAPPDATA,
# the XDG dirs, CLAUDE_CONFIG_DIR, a user config whose Claude home is empty and whose quota readers are off, and
# an empty git config. Nothing outside the directory is read or written, and nothing leaves the machine: the
# origin is a bare repository beside the project.
#
# Usage: sh scripts/screenshots-demo.sh <dir holding the caster binary> <work dir, created empty>
# Each capture is written to <work dir>/captures/<name>.txt: the command on the first line, its output after.
set -eu

bin_dir="${1:?usage: screenshots-demo.sh BIN_DIR WORK_DIR}"
work="${2:?usage: screenshots-demo.sh BIN_DIR WORK_DIR}"
if command -v cygpath >/dev/null 2>&1; then
  bin_dir="$(cygpath -u "$bin_dir")"
  work="$(cygpath -u "$work")"
fi
bin_dir="$(cd "$bin_dir" && pwd)"
rm -rf "$work"
mkdir -p "$work"
work="$(cd "$work" && pwd)"

home="$work/home"
for d in .config .local/share .cache AppData/Roaming AppData/Local .claude agent ops; do mkdir -p "$home/$d"; done
mkdir -p "$work/captures"
export HOME="$home" USERPROFILE="$home"
export APPDATA="$home/AppData/Roaming" LOCALAPPDATA="$home/AppData/Local"
export XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" XDG_CACHE_HOME="$home/.cache"
export CLAUDE_CONFIG_DIR="$home/.claude"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME="acme dev" GIT_AUTHOR_EMAIL="dev@acme.example"
export GIT_COMMITTER_NAME="acme dev" GIT_COMMITTER_EMAIL="dev@acme.example"
# caster colours its text as on a terminal, though the output goes to a capture file; the images keep the colours.
export CLICOLOR_FORCE=1 COLUMNS=100
unset NO_COLOR 2>/dev/null || true
unset CLAUDECODE CLAUDE_CODE_ENTRYPOINT CASTER_AGENT_SHELL CASTER_SESSION 2>/dev/null || true
export PATH="$bin_dir:$PATH"

# Windows tools read forward-slash paths with a drive letter; elsewhere the path is used as it is.
native() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

cat > "$home/caster-user.toml" <<EOF
schema = 1

[claude]
home = '$(native "$home/agent")'
cli = 'caster-demo-no-claude'

[ops]
root = '$(native "$home/ops")'

[quota]
claude = false
EOF
export CASTER_CONFIG="$home/caster-user.toml"

# Commits get fixed, increasing dates, so the history reads like an afternoon's work.
minute=0
tick() {
  minute=$((minute + 7))
  stamp="$((1794324000 + minute * 60)) +0000"
  export GIT_AUTHOR_DATE="$stamp" GIT_COMMITTER_DATE="$stamp"
}

git init -q --bare -b main "$work/origin.git"
git init -q -b main "$work/acme-api"
cd "$work/acme-api"
git remote add origin "$(native "$work/origin.git")"

mkdir -p src tests scripts
printf '# acme-api\n\nBilling and webhooks for Acme.\n' > README.md
printf '#!/bin/sh\n# The project gate: its lint and tests.\nset -eu\ntest -f README.md\n' > scripts/check.sh
printf 'pub fn invoice_total(lines: &[i64]) -> i64 {\n    lines.iter().sum()\n}\n' > src/billing.rs
tick
git add -A
git commit -q -m "Initial commit"
git push -q origin main

# Adopt caster: the generic preset, the project's own gate, an owner gate and an executor.
caster init --preset generic --id acme-api --yes >/dev/null
sed -e 's|^verify = ""|verify = "sh scripts/check.sh"|' \
    -e 's|^require_private = "verify"|require_private = false|' caster.toml > caster.toml.new
mv caster.toml.new caster.toml
cat >> caster.toml <<'EOF'

[[owner_gates]]
name = "billing-beta"
covers = ["B1-*"]

[executors.codex]
enabled = true
EOF
caster gate install >/dev/null
tick
git add -A
git commit -q -m "Owner 2026-11-10: adopt caster" -m "Caster-Stage: owner"

plan() {
  tick
  caster slice new "$1" --title "$2" --commit >/dev/null
}

# A brief in the fixed sections, with an acceptance block whose run: lines execute at merge.
brief() {
  id="$1" title="$2" file="$3" executor="${4:-claude}"
  caster brief new "$id" >/dev/null
  cat > "docs/process/briefs/$id.md" <<EOF
# $id: $title
<!-- caster mode=FULL executor=$executor effort=high -->
## Goal
$title, behind the existing billing API, with tests.
## Inputs
- \`README.md\`
- \`src/billing.rs\`
## Behaviours
- \`$file\` implements it and the gate passes.
## Code map
- \`$file:1\` - the new module
## Acceptance
\`\`\`acceptance
run: test -f $file
entry: tests/api.rs::$(printf '%s' "$id" | tr 'A-Z-' 'a-z_')
\`\`\`
## Out of scope
Pricing pages and the dashboard.
## Coordination
touches: $file
## Stop rule
Stop when the acceptance passes.
## Effort
Three hours.
EOF
  caster brief lint "$id" >/dev/null
  tick
  caster brief commit "$id" -m "$title" >/dev/null
}

root_native="$(native "$PWD")"
transcript="$(native "$home/agent/orch-1.jsonl")"
: > "$home/agent/orch-1.jsonl"

hook() {
  printf '%s' "$2" | caster hook "$1" >/dev/null
}

# The owner makes this session the orchestrator, as typing /caster:orchestrate does.
hook user-prompt "{\"session_id\":\"orch-1\",\"transcript_path\":\"$transcript\",\"cwd\":\"$root_native\",\"hook_event_name\":\"UserPromptSubmit\",\"prompt\":\"/caster:orchestrate\"}"

# A lane: the orchestrator's launch, Claude Code's worktree, the lane's commit through the gate, its report.
launch() {
  id="$1" agent="$2"
  prompt="$(caster lane plan "$id" --json | sed -n 's/.*"prompt": *"\([^"]*\)".*/\1/p' | head -n 1)"
  hook pre-tool-use "{\"session_id\":\"orch-1\",\"transcript_path\":\"$transcript\",\"cwd\":\"$root_native\",\"hook_event_name\":\"PreToolUse\",\"tool_name\":\"Agent\",\"tool_input\":{\"subagent_type\":\"caster:lane\",\"description\":\"Lane $id\",\"prompt\":\"$prompt\"},\"tool_use_id\":\"toolu_$agent\"}"
  lane="$work/lanes/agent-$agent"
  git worktree add -q -b "worktree-agent-$agent" "$lane" main
  hook subagent-start "{\"session_id\":\"orch-1\",\"transcript_path\":\"$transcript\",\"cwd\":\"$(native "$lane")\",\"hook_event_name\":\"SubagentStart\",\"agent_id\":\"$agent\",\"agent_type\":\"caster:lane\"}"
}

build() {
  id="$1" agent="$2" file="$3" summary="$4"
  lane="$work/lanes/agent-$agent"
  (
    cd "$lane"
    export CASTER_AGENT_SHELL=1 CASTER_SESSION=orch-1
    caster lane setup --id "$id" >/dev/null
    printf '// %s\npub fn run() {}\n' "$summary" > "$file"
    git add -- "$file"
    tick
    caster lane commit "$id" -m "$summary" >/dev/null
  )
  sha="$(git -C "$lane" rev-parse --short=7 HEAD)"
  cat > "$work/report-$id.md" <<EOF
Slice: $id
Commit: $sha
Accepted: yes
Changed: $file, tests/api.rs (+164 -12)
Numbers: 41 tests; p95 38 ms (bar 50)
Deviations: none
Open: none
Gate: passed full 2m41s
EOF
  caster lane report "$id" --file "$(native "$work/report-$id.md")" >/dev/null
}

review() {
  id="$1" sha="$2" body="$3"
  caster review packet "$id" >/dev/null
  printf 'Review done.\n\n```json\n%s\n```\n' "$body" > "$work/review-$id.md"
  caster review record "$id" --file "$(native "$work/review-$id.md")" >/dev/null
}

merge() {
  id="$1" summary="$2"
  caster merge stage "$id" >/dev/null
  tick
  caster merge finish "$id" --summary "$summary" >/dev/null
}

# One capture: `# <note>` when $note is set (where the command runs), the command as typed, then everything
# it printed. A failing command is captured too (a refusal is often the point).
note=""
capture() {
  name="$1"
  shift
  shown=""
  for a in "$@"; do
    case "$a" in *" "*) a="\"$a\"" ;; esac
    shown="$shown $a"
  done
  {
    if [ -n "$note" ]; then printf '# %s\n' "$note"; fi
    printf '$ caster%s\n' "$shown"
    caster "$@" 2>&1 || true
  } > "$work/captures/$name.txt"
}

# The plan: three tracks of the billing milestone.
plan B1-INV "Invoice numbering"
plan W1-SIG "Signed webhook payloads"
plan B1-PRO "Prorate plan changes"
plan W1-DLQ "Dead-letter queue for webhooks"
plan P1-OBS "Request tracing"
tick
capture slice-new slice new B1-TAX --title "Tax lines on invoices" --commit

# B1-INV: built, reviewed clean, merged and pushed.
brief B1-INV "Invoice numbering" src/invoice.rs
launch B1-INV a1f4c2e9b07d44a51
build B1-INV a1f4c2e9b07d44a51 src/invoice.rs "number invoices per account"
sha="$(git -C "$work/lanes/agent-a1f4c2e9b07d44a51" rev-parse --short=7 HEAD)"
review B1-INV "$sha" "{\"id\":\"B1-INV\",\"sha\":\"$sha\",\"reviewer\":\"sonnet\",\"lenses\":[{\"name\":\"correctness\",\"score\":9},{\"name\":\"tests\",\"score\":8}],\"verdict\":\"merge\",\"confirmed\":\"Invoice numbers are unique per account and gapless.\",\"findings\":[],\"also\":[]}"
merge B1-INV "invoice numbering"
git push -q --no-verify origin main

# W1-SIG: built and reviewed; two findings. Nothing merges until each has a decision.
brief W1-SIG "Signed webhook payloads" src/webhooks.rs
launch W1-SIG c3d8e1f2a9b04c6d7
build W1-SIG c3d8e1f2a9b04c6d7 src/webhooks.rs "sign webhook payloads"
sha="$(git -C "$work/lanes/agent-c3d8e1f2a9b04c6d7" rev-parse --short=7 HEAD)"
review W1-SIG "$sha" "{\"id\":\"W1-SIG\",\"sha\":\"$sha\",\"reviewer\":\"sonnet\",\"lenses\":[{\"name\":\"correctness\",\"score\":7},{\"name\":\"security\",\"score\":6},{\"name\":\"tests\",\"score\":8}],\"verdict\":\"merge_with_fixes\",\"confirmed\":\"Every outgoing webhook carries an HMAC-SHA256 signature header.\",\"findings\":[{\"n\":1,\"severity\":\"MUST\",\"lens\":\"security\",\"file\":\"src/webhooks.rs\",\"line\":42,\"summary\":\"The signature is compared with ==, not in constant time.\",\"evidence\":\"verify() returns expected == given\",\"failure_scenario\":\"a timing attack recovers a valid signature byte by byte\",\"fix\":\"compare with a constant-time equality\",\"decision\":null},{\"n\":2,\"severity\":\"SHOULD\",\"lens\":\"tests\",\"file\":\"tests/api.rs\",\"line\":88,\"summary\":\"No test covers a stale timestamp.\",\"evidence\":\"the tolerance branch has no test\",\"failure_scenario\":\"a replayed payload older than 5 minutes is accepted\",\"fix\":\"add a test with a 6-minute-old timestamp\",\"decision\":null}],\"also\":[]}"
capture review-check-open review check W1-SIG
caster merge stage W1-SIG >/dev/null
capture merge-undecided merge finish W1-SIG --summary "signed payloads"
caster merge abort W1-SIG >/dev/null
caster review decide W1-SIG 1 fix --reason "a real timing leak" >/dev/null
caster review decide W1-SIG 2 later --reason "the replay tests land with W1-DLQ" >/dev/null
capture review-digest review show W1-SIG --digest
capture review-check review check W1-SIG

# B1-PRO: a lane building now. W1-DLQ: briefed, for the executor. P1-OBS: planned only.
brief B1-PRO "Prorate plan changes" src/proration.rs
launch B1-PRO e5b7a9c1d3f20e4b6
brief W1-DLQ "Dead-letter queue for webhooks" src/dlq.rs codex

# A brief the lint refuses: an acceptance line that reaches the network, and sections left out.
caster brief new B1-TAX >/dev/null
cat > docs/process/briefs/B1-TAX.md <<'BRIEF'
# B1-TAX: Tax lines on invoices
<!-- caster mode=FULL executor=claude effort=high -->
## Goal
Add tax lines to invoices.
## Acceptance
```acceptance
run: curl https://tax.example/rates > rates.json
```
BRIEF
capture brief-lint-bad brief lint B1-TAX
capture brief-lint brief lint B1-PRO
git checkout -q -- docs/process 2>/dev/null || true
rm -f docs/process/briefs/B1-TAX.md

# An owner question for the billing-beta gate. It blocks no slice, so `caster next` still lists launches and
# briefs while it waits (a question that blocked a slice would sit beside that slice's launch: `next` does not
# hold a launch back for an open question).
caster ask add --title "Billing beta audience" \
  --question "Who gets the billing beta first?" \
  --context "Invoice numbering is pushed and proration is building. The beta opens once both are merged." \
  --option "1=Internal accounts only, for one week" --option "2=Ten pilot customers" \
  --default 1 >/dev/null

capture status-card status --card
capture next next
capture lane-show lane show B1-INV
capture slice-explain slice explain B1-INV
capture ask-list ask list

# An agent's shell (the marker every agent Bash command carries) tries an owner act.
(
  export CASTER_AGENT_SHELL=1 CASTER_SESSION=orch-1
  note="in a lane's shell, which carries the agent marker"
  capture agent-hold hold --reason "pause everything"
)

# The engine of the app's Engine panel and Agents (docs/design/engine.md §9), seeded after every capture so no
# CLI image changes: an engine whose lock was taken on another machine (so it reads live), B1-PRO's build step
# running with its stream, and three finished steps. The times are fixed, at the demo's snapshot time.
engine="$home/ops/acme-api/engine"
mkdir -p "$engine/steps"
printf '%s\n' '{"pid": 4242, "started_at": "2026-11-10T17:30:00Z", "host": "demo-engine-host", "version": "0.1.0"}' \
  > "$engine/engine.lock"
printf '%s\n' '{"v": 1, "state": "running", "reason": "", "pid": 4242, "started_at": "2026-11-10T17:30:00Z", "running": ["20261110-0004-build-B1-PRO"], "last_tick": "2026-11-10T18:04:00Z"}' \
  > "$engine/state.json"
step() {
  # step ID KIND SLICE STATE STARTED ENDED ROLE MODEL USD RESULT
  if [ -n "$7" ]; then
    agent="\"agent\": {\"role\": \"$7\", \"model\": \"$8\", \"session_id\": \"$1-session\", \"pid\": null, \"pid_started\": null, \"cwd\": \"\"}, \"cost\": {\"usd_estimate\": $9, \"input\": 18200, \"output\": 2400, \"cache_read\": 412000},"
  else
    agent=""
  fi
  ended="null"
  [ -n "$6" ] && ended="\"$6\""
  printf '{"v": 1, "step": "%s", "kind": "%s", "slice": "%s", "attempt": 1, "state": "%s", "started_at": "%s", "ended_at": %s, "action": "%s %s", %s "questions": [], "result": "%s", "error": null, "recoveries": 0, "resumable": false}\n' \
    "$1" "$2" "$3" "$4" "$5" "$ended" "$2" "$3" "$agent" "${10}" > "$engine/steps/$1.json"
}
step 20261110-0001-push push W1-SIG done 2026-11-10T17:31:00Z 2026-11-10T17:31:20Z "" "" "" "pushed 2 commits"
step 20261110-0002-brief-W1-DLQ brief W1-DLQ done 2026-11-10T17:34:00Z 2026-11-10T17:39:00Z brief_writer claude-sonnet-5 0.12 "brief committed"
step 20261110-0003-review-W1-SIG review W1-SIG done 2026-11-10T17:40:00Z 2026-11-10T17:47:00Z reviewer claude-opus-5-5 0.31 "review recorded: merge with fixes"
step 20261110-0004-build-B1-PRO build B1-PRO running 2026-11-10T17:52:00Z "" lane claude-sonnet-5 0.84 ""
said() {
  printf '{"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "%s"}]}}\n' "$1"
}
tool() {
  printf '{"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "%s", "name": "%s", "input": {"command": "%s", "description": "%s"}}]}}\n' "$1" "$2" "$3" "$4"
}
{
  printf '%s\n' '{"type": "system", "subtype": "init", "session_id": "20261110-0004-build-B1-PRO-session", "cwd": "."}'
  said 'Reading the brief of **B1-PRO**: prorate plan changes mid-cycle.'
  tool toolu_01 Bash 'cargo test proration' 'Run the proration tests'
  tool toolu_02 Bash 'cargo test -p acme-billing' 'Run the billing tests'
  said 'Proration is in: a mid-cycle upgrade credits the unused days. 14 billing tests pass; running the gate next.'
} > "$engine/steps/20261110-0004-build-B1-PRO.jsonl"
{
  said 'Reviewing **W1-SIG** against its brief.'
  tool toolu_03 Bash 'git diff --stat main...HEAD' 'Show the lane diff stat'
  said 'Two findings: the signature compare is not constant-time, and no test covers a stale timestamp.'
} > "$engine/steps/20261110-0003-review-W1-SIG.jsonl"
{
  said 'The brief of **W1-DLQ** is written: a dead-letter queue for webhooks that fail five times.'
} > "$engine/steps/20261110-0002-brief-W1-DLQ.jsonl"
