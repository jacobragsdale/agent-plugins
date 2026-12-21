# Agent Plugins ecosystem deck • editorial reference

Use the same nouns in titles, diagrams, examples and captions. Preserve literal UI labels, product names, commands and filenames. Use sentence case for slide titles.

## The distribution model

Teams publish **plugins** to the **marketplace**. An employee selects **local agents** in the **web portal**. The **Agent Plugins CLI** installs the plugin in those local agents. A deployment pipeline uses the same CLI to export plugins for a **cloud agent**. An AI agent can then follow a **skill** or call a **tool** via an **MCP server**.

| Term | Use in this deck |
| --- | --- |
| Agent Plugins | Product name. Use a specific component as the subject when explaining an action. |
| AI agent | General term for the software that follows a skill or calls a tool. Keep “agent” explicit. Avoid switching to app, assistant, client, bot or runtime. |
| Local agent | An AI agent an employee uses on a workstation or virtual desktop (VDI). A device is the host. An installation sentence names the local agent as the destination. |
| Cloud agent | An AI agent running in a managed workload, such as a container. The deployment pipeline exports plugins for the cloud agent. The deployment owner controls refresh. |
| Marketplace | The shared service for publishing, discovering and distributing plugins. The catalog is its searchable set of listings. |
| Web portal | The browser interface for the marketplace. Employees search, review and confirm here. The web portal does not run the plugin. |
| Agent Plugins CLI | The command-line interface. It acts as the local helper, runs sync, supports AI agent search and powers publishing and export. Use lowercase agent-plugins only in commands, paths and identifiers. |
| Plugin | The versioned unit a team publishes. It can include skills, MCP server definitions or both. Use plugin consistently, even when the API calls it a package. |
| Skill | Reusable instructions for an AI agent. Use “follow a skill” or “run a skill”. A skill alone does not grant access to a service. |
| MCP server | A remote service that exposes tools through the Model Context Protocol (MCP). Agent Plugins distributes the connection definition. The service runs separately. |
| Tool | An operation an AI agent can call through an MCP server. Distinguish the operation from the service and its connection definition. |
| Starter bundle | A named collection of plugins, such as the Data Engineering Starter Kit. Versions belong to plugins. A bundle can change membership. |
| Listing | Searchable description, publisher and discovery metadata. A listing edit can leave installed plugin files unchanged. |
| Version | A specific plugin release. A pinned version stays fixed during routine sync. |
| Archive | The stored ZIP file for a plugin version. Distinguish deletion of an archive from removal of copies in AI agents. |

## Agent names in examples and screenshots

Use **Cursor** and **GitHub Copilot** for the connected local agents on the demo workstation. Use **Claude Code** in full when describing its separate skills directory. Check other examples against the supported names in `agent-plugins agents`.

## People and permissions

| Term | Meaning |
| --- | --- |
| Employee | Person who selects local agents and confirms plugin changes. |
| Author | Person preparing a plugin. Publishing requires the appropriate role. |
| Publishing team | Team maintaining the plugin, its instructions and its releases. |
| Member, Publisher, Owner | Exact team roles. Use the capitalized names for role-specific permissions. |
| Marketplace administrator | Person who manages marketplace-wide reviews, verification, promotion and exceptional actions. |
| IT | Sets device and authentication policy. The connected system enforces access to its own data. |
| Deployment owner | Person responsible for refreshing a cloud agent’s deployed files. This is an operational responsibility, separate from the Owner role. |
| Verified team, Official plugin | Separate indicators of publisher verification and plugin status. Neither guarantees a correct result. |
| Public, private | Public means available across the internal marketplace. Private restricts the audience. A match or recommendation cannot grant access. |

## Verbs and claims

- **Publish** a plugin to the marketplace. **Install** it in named local agents. **Export** it for a cloud agent. **Run** a skill or **call** a tool. Keep these four actions distinct in diagrams as well as prose.
- **Sync** means the CLI periodically reconciles marketplace plugins in local agents. The 15-minute schedule is a check interval. State whether changes require confirmation.
- **Withdraw** one version (yank), **revoke** a plugin, **purge** an archive. Name the scope, the actor and the timing. Never imply that revocation erases exported files.
- **Validate** describes automated checks. **Review** describes a person examining a change. **Verify** names the evidence checked, such as an archive digest.
- **Active users** counts people whose devices checked in during a period. Keep this metric separate from the informal pilot user count, cloud exports and task success.
- Spell out unfamiliar abbreviations on first use. Reuse the same overnight report example throughout. Label demo data, illustrative outcomes and proposed responsibilities.
