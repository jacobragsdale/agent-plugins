---
name: feedback
description: Send feedback or a bug report about an installed marketplace skill or MCP server to its owners with the agent-plugins CLI. Use only when the user explicitly asks to report a problem, file a bug, or send feedback or a suggestion about a skill or MCP server — not when a result merely disappoints them.
---

# Feedback to a package's owners

The owners of every marketplace skill and MCP server read feedback in a simple
inbox on the package page. This skill sends it for the user.

## When

For a concrete issue with a guide, offer to draft a report once. Only send
after the user agrees. For a maintainer, use `agent-plugins inbox <team> --json`
to list open reports. Use `agent-plugins resolve <id> --json` after the
maintainer confirms a fix.

## How

1. Identify the package as `<ns>/<id>`. `agent-plugins list --json` shows what
   is installed; an installed skill folder `data-team-query` belongs to the
   `data-team` namespace.
2. Draft the text with the user: what they tried, what happened, what they
   expected. Leave out code, file paths, customer data, and anything secret.
3. For an MCP server that fails, add `--include-mcp-test`: the CLI attaches a
   sanitized connection check (HTTP status, error kind, missing runtime; no
   secrets).
4. Preview, show the user exactly what will be sent and to whom, and send only
   after they agree:

   ```
   agent-plugins feedback <ns>/<id> "<text>" --kind bug|improvement --json            # preview
   agent-plugins feedback <ns>/<id> "<text>" --kind bug|improvement --yes --json      # send
   ```

The CLI adds the installed version, the AI agent, the operating system, and its
own version. It never attaches the conversation.
