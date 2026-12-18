---
description: Draft a GSlicer and GPrint beta usability report and file it as a GitHub issue after you approve it
argument-hint: [what you were trying to do]
allowed-tools: Bash(uname *) Bash(sw_vers *) Bash(cat /etc/os-release) Bash(git remote get-url *) Bash(gh repo view *) Bash(gh auth status)
---

Follow `.agents/skills/beta-feedback/SKILL.md` from start to finish. It is the single source for the questions, diagnostics, redaction rules and issue format.

If the tester gave arguments, use them as the answer to the first question: $ARGUMENTS

Two rules hold even if that file cannot be read:

1. Remove passwords, invite links and codes, account names, IP and MAC addresses, email addresses and personal paths before showing anything.
2. Show the exact title, labels and body, and run `gh issue create` only after the tester says yes.
