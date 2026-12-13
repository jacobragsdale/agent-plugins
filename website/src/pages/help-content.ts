/* Bundled Markdown help guides rendered via @basis/ui/markdown with quick Copy Markdown support. */

interface HelpTopic {
  readonly id: string;
  readonly title: string;
  readonly summary: string;
  readonly markdown: string;
}

const defaultHelpTopic: HelpTopic = {
  id: "getting-started",
  markdown: `# Getting started with Agent Plugins

Install skills and approved MCP servers once and keep them synced across Claude Desktop / Cowork, Cursor, Grok Build, GitHub Copilot, and Claude Code.

> [!TIP]
> Most teams publish a **Starter Kit** bundle on the Home page so you can install every skill and MCP server your team relies on in one click.

## 1. Install the desktop app

Download the installer for your PC from the [Home page](/#download). On Windows VDIs the installer runs per-user and requires no administrator elevation.

## 2. Install skills and MCP servers

Click **Install** on any package or bundle page to open it directly in the desktop app, or use the headless CLI:

\`\`\`bash
agent-plugins install official/sql-review
agent-plugins install official/onboarding
\`\`\`

## 3. Claude Cowork skills

Claude Cowork imports skills as a \`.zip\` bundle. Click **Export for Claude Cowork (.zip)** on any skill or bundle page and upload it under **Customize → Skills**.

## How installation flows

\`\`\`mermaid
flowchart LR
  Portal[Marketplace Portal] --> App[Desktop App / CLI]
  App --> Store[Marketplace API]
  App --> Editors[Cursor / Copilot / Claude]
\`\`\`
`,
  summary: "Install the desktop app, add starter kits, and sync skills across AI assistants.",
  title: "Getting started",
};

const helpTopics: readonly HelpTopic[] = [
  defaultHelpTopic,
  {
    id: "publish",
    markdown: `# Publishing skills and MCP servers

Anyone at the firm can publish to their personal namespace, or to a shared team space they belong to.

## Publishing a skill

1. Open [Publish skill](/publish).
2. Choose your personal or team space.
3. Write a \`SKILL.md\` with YAML frontmatter (\`name\` and \`description\`), or upload a \`.zip\` archive containing \`skills/<name>/SKILL.md\` and supporting files.
4. Run **Dry-run check** to verify validation before publishing.

\`\`\`markdown
---
name: sql-review
description: "Reviews SQL queries and migrations for index coverage and safe locks."
---

# SQL Review

Always check \`EXPLAIN (ANALYZE, BUFFERS)\` before approving schema changes.
\`\`\`

> [!NOTE]
> Relative Markdown links (\`./examples/query.sql\`) and archive images (\`./diagram.png\`) are rendered automatically in the package file viewer.

## Publishing an MCP server

1. Open [Publish MCP server](/publish/mcp).
2. Prefer **Remote Streamable HTTP** over local \`stdio\` commands whenever possible.
3. Never hard-code secrets in headers or environment variables — reference them as \`\${TOKEN}\` placeholders so each user supplies their own credential securely.
`,
    summary: "Author SKILL.md packages, configure remote MCP servers, and run dry-run checks.",
    title: "Publishing guide",
  },
  {
    id: "manifest",
    markdown: `# Package layout and manifest

Every package archive is a standard \`.zip\` file validated before storage.

## Minimal skill archive

\`\`\`text
skills/
  my-skill/
    SKILL.md
    examples/
      sample.sql
\`\`\`

## Optional \`agent-plugins.json\`

Include an \`agent-plugins.json\` at the archive root when you want custom metadata or to combine skills and MCP servers in one package:

\`\`\`json
{
  "name": "SQL Review",
  "description": "Checks SQL migrations and execution plans.",
  "skills": ["skills/sql-review"]
}
\`\`\`

## Remote \`mcp.json\`

\`\`\`json
{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
  "mcpServers": {
    "warehouse": {
      "type": "streamable-http",
      "url": "https://mcp.contoso.internal/warehouse",
      "auth": "negotiate"
    }
  }
}
\`\`\`
`,
    summary: "Archive folder layout, SKILL.md frontmatter, agent-plugins.json, and mcp.json.",
    title: "Manifest reference",
  },
  {
    id: "ci",
    markdown: `# Publishing from Git & CI

Teams can manage skills in a Git repository so pull requests validate changes and merges to \`main\` publish automatically.

## Setup

1. Open your team page under [Teams](/teams) and click **CI & tokens**.
2. Create a scoped **publish** token (prefix \`ap_pub_\`) and store it in your CI secret store as \`AGENT_PLUGINS_TOKEN\`.
3. Copy the ready-to-use pipeline snippet for Azure DevOps, Jenkins, GitHub Actions, or GitLab CI.

> [!IMPORTANT]
> Pull-request validation (\`agent-plugins validate --repo .\`) requires no credentials. Only protected merges to \`main\` should receive \`AGENT_PLUGINS_TOKEN\`.

## Dry-run from the CLI

\`\`\`bash
agent-plugins validate --repo .
agent-plugins publish-repo . --namespace data-team --dry-run
\`\`\`
`,
    summary:
      "Connect Azure DevOps, GitHub Actions, GitLab CI, or Jenkins with scoped publish tokens.",
    title: "CI publishing",
  },
];

function findHelpTopic(topicId: string | undefined): HelpTopic {
  return helpTopics.find((topic) => topic.id === topicId) ?? defaultHelpTopic;
}

export { findHelpTopic, helpTopics };
export type { HelpTopic };
