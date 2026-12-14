# agent_prompt.awk: GHA-AGENT-01, no event text inside an agent step. Deny by default; scoped to the agent step by indentation. Observed 2026-12-11 under gawk 5.2.1, mawk and busybox awk.
# Reads the files named on the command line (git-fed through xargs -0). POSIX awk.
# The agent actions are the ERE alternation in the AGENT_ACTIONS environment variable; unset, it defaults to the list in agents-in-workflows.md ("Agent File List"), and the selftest keeps the two equal. Set AGENT_ACTIONS to extend it.
# The scope runs from the agent action's uses: line to the next line at or above the step's indent, so a precheck step's env: is not hit
# and markdown bullets inside a prompt: | block do not end the scope.
# A prompt:, direct_prompt:, claude_args: or custom_instructions: key whose value holds ${{ opens a scope too, whatever action it sits under (an agent action the list lacks).
# Prints FILE:LINE: event text in agent step: EXPR (operand: OPERAND)   for each ${{ }} expression that names github.event., github.event[,
# github.head_ref, toJSON or toJson, except the operands github.event.OBJECT.number, github.event.OBJECT.id and inputs.*_number, *_id, *_sha (OPERAND is the one that tripped it).
# Prints FILE:LINE: input in agent step, read its producer: EXPR   for each inputs.NAME of a workflow_dispatch or workflow_call that is not identifier-shaped (NAME ending _number, _id or _sha): the caller may pass log or PR text.
# Prints FILE:LINE: step output in agent step, read its producer: EXPR   for each ${{ steps.X.outputs.Y }} on a line that names no token: an earlier step may have laundered event text into it.
# Limit: an expression split across lines is not seen. Prints nothing when clean.
BEGIN {
  AG = ENVIRON["AGENT_ACTIONS"]
  if (AG == "") AG = "anthropics/claude-code-(base-)?action|anthropics/claude-code-security-review|openai/codex-action|google-github-actions/run-gemini-cli|google-gemini/gemini-cli-action|actions/ai-inference|github/ai-moderator|ask-bonk/ask-bonk|pullfrog/pullfrog|github/gh-aw-actions/"
  AG = "uses:[[:space:]]*[\"']?(" AG ")"
}
FNR == 1 { a = 0 }
a && $0 !~ /^[[:space:]]*(#|$)/ { match($0, /^[[:space:]]*/); if (RLENGTH <= b) a = 0 }
$0 ~ AG {
  match($0, /^[[:space:]]*/); b = RLENGTH; if ($0 !~ /^[[:space:]]*-/) b -= 2; a = 1
}
!a && /^[[:space:]]*(prompt|direct_prompt|claude_args|custom_instructions):/ && /[$][{][{]|[|>][-+]?[[:space:]]*$/ {
  match($0, /^[[:space:]]*/); b = RLENGTH; a = 1
}
a {
  s = $0
  while (match(s, /\$\{\{[^}]*\}\}/)) {
    e = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
    t = e
    gsub(/github\.event\.[a-z_]+\.(number|id)([^A-Za-z0-9_.]|$)/, " ", t)
    gsub(/inputs\.[A-Za-z0-9_-]*_(number|id|sha)([^A-Za-z0-9_-]|$)/, " ", t)
    if (t ~ /github\.(event[.[]|head_ref)|toJSON|toJson/) {
      match(t, /github\.event[.[][^[:space:]}|&)]*|github\.head_ref|toJSON|toJson/)
      print FILENAME ":" FNR ": event text in agent step: " e " (operand: " substr(t, RSTART, RLENGTH) ")"
    } else if (t ~ /inputs\.[A-Za-z0-9_-]+/)
      print FILENAME ":" FNR ": input in agent step, read its producer: " e
    else if (e ~ /^\$\{\{[[:space:]]*steps\.[A-Za-z0-9_-]+\.outputs\./ && $0 !~ /[Tt]oken/)
      print FILENAME ":" FNR ": step output in agent step, read its producer: " e
  }
}
