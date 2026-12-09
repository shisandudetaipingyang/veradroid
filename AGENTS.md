# VeraDroid Agent Rules
- Keep changes minimal, zero external crates, and preserve `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Run `sh tests/agent-rules-lint.sh` before finishing.
- Never disable `*Activity`, `*.account.*`, `*Login*`, or `*Authenticator*`; never write to Kindle system partitions.
