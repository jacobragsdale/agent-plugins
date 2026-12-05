import { Component, computed, input } from "@angular/core";
import type { McpEnv, McpFacts } from "../api";
import { authLabel, runtimeLabel, transportLabel } from "../mcp";

/** One variable a server reads: whether it's needed, whether it's secret, and where to get a value. */
@Component({
  selector: "app-mcp-env-row",
  template: `
    <code>{{ env().name }}</code>
    <span class="muted">{{ flags() }}</span>
    @if (env().description; as description) {
      <span class="description">{{ description }}</span>
    }
    @if (env().helpUrl; as help) {
      <a [href]="help" target="_blank" rel="noopener">Where to get it</a>
    }
  `,
  styles: `
    :host {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      gap: 0.25rem 0.5rem;
    }
    .description {
      flex-basis: 100%;
    }
  `
})
export class McpEnvRow {
  public readonly env = input.required<McpEnv>();

  protected readonly flags = computed(() => [this.env().required ? "required" : "optional", ...(this.env().secret ? ["secret"] : [])].join(", "));
}

/** What one MCP server runs or connects to, how it signs in, and what each person has to set up. */
@Component({
  selector: "app-mcp-server-facts",
  imports: [McpEnvRow],
  template: `
    <dl>
      <dt>Server</dt>
      <dd>
        <strong>{{ server().name }}</strong> <span class="muted">({{ transport() }})</span>
      </dd>
      <dt>{{ remote() ? "Connects to" : "Runs" }}</dt>
      <dd>
        <code>{{ target() }}</code>
      </dd>
      @for (fact of facts(); track fact.label) {
        <dt>{{ fact.label }}</dt>
        <dd>{{ fact.value }}</dd>
      }
      <dt>You set</dt>
      <dd>
        @for (env of server().env; track env.name) {
          <app-mcp-env-row [env]="env" />
        } @empty {
          Nothing
        }
      </dd>
    </dl>
  `,
  styles: `
    dl {
      display: grid;
      grid-template-columns: max-content 1fr;
      gap: 0.35rem 1rem;
      margin: 0;
      padding: 0.75rem 1rem;
      border: var(--border);
      border-radius: var(--radius-small);
    }
    dt {
      color: var(--muted);
    }
    dd {
      display: grid;
      gap: 0.35rem;
      margin: 0;
      overflow-wrap: anywhere;
    }
  `
})
export class McpServerFacts {
  public readonly server = input.required<McpFacts>();

  protected readonly remote = computed(() => this.server().transport !== "stdio");
  protected readonly transport = computed(() => transportLabel(this.server().transport));
  protected readonly target = computed(() => {
    const server = this.server();
    return this.remote() ? (server.url ?? "") : [server.command ?? "", ...server.args].join(" ").trim();
  });

  /** Sign-in, headers, and the runtime a local server needs, where there are any. */
  protected readonly facts = computed(() => {
    const server = this.server();
    const auth = authLabel(server.auth ?? "none");
    const runtime = server.runtime ?? null;
    return [
      ...(auth === null ? [] : [{ label: "Signs in with", value: auth }]),
      ...(server.headerNames.length === 0 ? [] : [{ label: "Sends", value: server.headerNames.map((name) => `${name} header`).join(", ") }]),
      ...(runtime === null ? [] : [{ label: "Needs", value: `${runtimeLabel(runtime)} on the PC` }])
    ];
  });
}
