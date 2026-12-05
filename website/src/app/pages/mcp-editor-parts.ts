import { Component, computed, input, model, output } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatButtonToggleModule } from "@angular/material/button-toggle";
import { MatCheckboxModule } from "@angular/material/checkbox";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatSelectModule } from "@angular/material/select";
import type { McpAuth } from "../api";
import type { FormProblem, HeaderForm, HeaderTemplate, ServerForm, VariableForm } from "../mcp";
import { addHeader, factsOf, mcpJsonText, referencedVariables, runtimeLabel, runtimeOf, transportOf, variable } from "../mcp";
import { trustCopy } from "../trust";
import { Icon } from "../shared/icon";
import { McpServerFacts } from "../shared/mcp-server-facts";
import { WorksInList } from "../shared/works-in";

function valueOf(event: Event): string {
  return event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement ? event.target.value : "";
}

const authChoices: readonly { readonly value: McpAuth; readonly label: string }[] = [
  { value: "none", label: "None, or only the headers below" },
  { value: "negotiate", label: "Windows sign-in (Negotiate)" },
  { value: "entra", label: "Microsoft Entra ID" }
];

/** Where a remote server lives, how it signs in, and the headers it sends. */
@Component({
  selector: "app-mcp-remote-fields",
  imports: [MatButtonModule, MatFormFieldModule, MatInputModule, MatSelectModule, Icon],
  template: `
    <mat-form-field appearance="outline" class="wide">
      <mat-label>Address</mat-label>
      <input matInput type="url" required placeholder="https://mcp.contoso.internal/warehouse" [value]="server().url" (input)="patch({ url: value($event) })" />
      <mat-hint>The server's MCP endpoint. Use <code>$&#123;NAME&#125;</code> for a part each person sets, like a tenant.</mat-hint>
    </mat-form-field>
    <div class="row">
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Transport</mat-label>
        <mat-select [value]="server().transport" (selectionChange)="setTransport($event.value)">
          <mat-option value="streamable-http">Streamable HTTP</mat-option>
          <mat-option value="sse">SSE (older servers)</mat-option>
        </mat-select>
      </mat-form-field>
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Sign-in</mat-label>
        <mat-select [value]="server().auth" (selectionChange)="setAuth($event.value)">
          @for (choice of authChoices; track choice.value) {
            <mat-option [value]="choice.value">{{ choice.label }}</mat-option>
          }
        </mat-select>
      </mat-form-field>
    </div>
    <h4>Headers</h4>
    @for (header of server().headers; track $index) {
      <div class="row header">
        <mat-form-field appearance="outline" subscriptSizing="dynamic">
          <mat-label>Header</mat-label>
          <input matInput [value]="header.name" (input)="setHeader($index, { name: value($event), value: header.value })" />
        </mat-form-field>
        <mat-form-field appearance="outline" subscriptSizing="dynamic" class="grow">
          <mat-label>Value</mat-label>
          <input matInput [value]="header.value" (input)="setHeader($index, { name: header.name, value: value($event) })" />
        </mat-form-field>
        <button mat-icon-button type="button" [attr.aria-label]="'Remove header ' + header.name" (click)="removeHeader($index)"><app-icon name="close" /></button>
      </div>
    }
    <div class="row">
      <button mat-stroked-button type="button" (click)="add('bearer')"><app-icon name="add" />Bearer token</button>
      <button mat-stroked-button type="button" (click)="add('api-key')"><app-icon name="add" />API key</button>
      <button mat-button type="button" (click)="add('custom')"><app-icon name="add" />Custom header</button>
    </div>
    <p class="muted">A secret never goes in the package: write <code>$&#123;TOKEN&#125;</code>, and each person sets their own in the app.</p>
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.75rem;
    }
    h4,
    p {
      margin: 0;
    }
    .wide,
    .grow {
      width: 100%;
      flex: 1 1 16rem;
    }
    .header {
      flex-wrap: nowrap;
      align-items: center;
    }
  `
})
export class McpRemoteFields {
  public readonly server = model.required<ServerForm>();

  protected readonly authChoices = authChoices;
  protected readonly value = valueOf;

  protected patch(changes: Partial<ServerForm>): void {
    this.server.set({ ...this.server(), ...changes });
  }

  protected setTransport(transport: unknown): void {
    if (transport === "streamable-http" || transport === "sse") {
      this.patch({ transport });
    }
  }

  protected setAuth(auth: unknown): void {
    const choice = authChoices.find((option) => option.value === auth);
    if (choice !== undefined) {
      this.patch({ auth: choice.value });
    }
  }

  protected setHeader(index: number, header: HeaderForm): void {
    this.patch({ headers: this.server().headers.map((existing, at) => (at === index ? header : existing)) });
  }

  protected removeHeader(index: number): void {
    this.patch({ headers: this.server().headers.filter((_header, at) => at !== index) });
  }

  protected add(template: HeaderTemplate): void {
    this.server.set(addHeader(this.server(), template));
  }
}

/** The command that starts a local server, its arguments, and where it runs. */
@Component({
  selector: "app-mcp-local-fields",
  imports: [MatFormFieldModule, MatInputModule],
  template: `
    <mat-form-field appearance="outline">
      <mat-label>Command</mat-label>
      <input matInput required placeholder="uvx" [value]="server().command" (input)="patch({ command: value($event) })" />
      <mat-hint>{{ runtimeHint() }}</mat-hint>
    </mat-form-field>
    <mat-form-field appearance="outline">
      <mat-label>Arguments</mat-label>
      <textarea matInput rows="3" placeholder="tickets-mcp&#10;--read-only" [value]="server().args.join('\\n')" (input)="patch({ args: value($event).split('\\n') })"></textarea>
      <mat-hint>One per line.</mat-hint>
    </mat-form-field>
    <mat-form-field appearance="outline">
      <mat-label>Working folder (optional)</mat-label>
      <input matInput [value]="server().cwd" (input)="patch({ cwd: value($event) })" />
      <mat-hint>A folder on the PC, such as $&#123;HOME&#125;/tickets. Most servers don't need one.</mat-hint>
    </mat-form-field>
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.75rem;
    }
    mat-form-field {
      width: 100%;
    }
  `
})
export class McpLocalFields {
  public readonly server = model.required<ServerForm>();

  protected readonly value = valueOf;
  protected readonly runtimeHint = computed(() => {
    const runtime = runtimeOf(this.server().command);
    return runtime === null
      ? "A program on the PATH, like uvx, npx, or docker. People need it before the server can start."
      : `People need ${runtimeLabel(runtime)} first; the app checks and tells them.`;
  });

  protected patch(changes: Partial<ServerForm>): void {
    this.server.set({ ...this.server(), ...changes });
  }
}

/** One variable: its name, its value for a local server, and what people need to know to set it. */
@Component({
  selector: "app-mcp-variable-row",
  imports: [MatButtonModule, MatCheckboxModule, MatFormFieldModule, MatInputModule, Icon],
  template: `
    <div class="row">
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Name</mat-label>
        <input matInput placeholder="API_TOKEN" [value]="entry().name" (input)="patch({ name: value($event) })" />
      </mat-form-field>
      @if (local()) {
        <mat-form-field appearance="outline" subscriptSizing="dynamic" class="grow">
          <mat-label>Value</mat-label>
          <input matInput [placeholder]="reference()" [value]="entry().value" (input)="patch({ value: value($event) })" />
        </mat-form-field>
      }
      <button mat-icon-button type="button" [attr.aria-label]="'Remove ' + entry().name" (click)="remove.emit()"><app-icon name="close" /></button>
    </div>
    <mat-form-field appearance="outline" subscriptSizing="dynamic">
      <mat-label>What it is</mat-label>
      <input matInput placeholder="Your personal token for the ticket system" [value]="entry().description" (input)="patch({ description: value($event) })" />
    </mat-form-field>
    <div class="row">
      <mat-form-field appearance="outline" subscriptSizing="dynamic" class="grow">
        <mat-label>Where to get it (optional)</mat-label>
        <input matInput type="url" placeholder="https://tickets.contoso.internal/tokens" [value]="entry().helpUrl" (input)="patch({ helpUrl: value($event) })" />
      </mat-form-field>
      <mat-checkbox [checked]="entry().required" (change)="patch({ required: $event.checked })">Required</mat-checkbox>
      <mat-checkbox [checked]="entry().secret" (change)="patch({ secret: $event.checked })">Secret</mat-checkbox>
    </div>
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.5rem;
      padding: 0.75rem 0;
      border-bottom: var(--border);
    }
    mat-form-field {
      width: 100%;
    }
    .row mat-form-field {
      width: auto;
    }
    .grow {
      flex: 1 1 14rem;
    }
  `
})
export class McpVariableRow {
  public readonly entry = model.required<VariableForm>();
  /** A local server passes a value in `env`; a remote one only reads it into its address and headers. */
  public readonly local = input.required<boolean>();
  public readonly remove = output();

  protected readonly value = valueOf;
  /** Left empty, a local server's value is `${NAME}`: each person sets it in the app. */
  protected readonly reference = computed(() => `\${${this.entry().name}}`);

  protected patch(changes: Partial<VariableForm>): void {
    this.entry.set({ ...this.entry(), ...changes });
  }
}

/** The variables a server reads, and any it references without describing. */
@Component({
  selector: "app-mcp-variables",
  imports: [MatButtonModule, McpVariableRow, Icon],
  template: `
    <h4>{{ local() ? "Environment variables" : "Values each person sets" }}</h4>
    @for (entry of server().variables; track $index) {
      <app-mcp-variable-row [entry]="entry" [local]="local()" (entryChange)="set($index, $event)" (remove)="removeAt($index)" />
    } @empty {
      <p class="muted">{{ local() ? "None. Add one for each setting the program reads." : "None: nothing in the address or headers is set by each person." }}</p>
    }
    @if (undescribed().length > 0) {
      <p class="notice">
        Used but not listed here: {{ undescribed().join(", ") }}.
        <button mat-button type="button" (click)="addUndescribed()">Add them</button>
      </p>
    }
    <div>
      <button mat-stroked-button type="button" (click)="addOne()"><app-icon name="add" />Add a variable</button>
    </div>
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.5rem;
    }
    h4,
    p {
      margin: 0;
    }
  `
})
export class McpVariables {
  public readonly server = model.required<ServerForm>();

  protected readonly local = computed(() => this.server().kind === "local");
  protected readonly undescribed = computed(() => {
    const listed = new Set(this.server().variables.map((entry) => entry.name.trim()));
    return referencedVariables(this.server()).filter((name) => !listed.has(name));
  });

  protected set(index: number, entry: VariableForm): void {
    this.server.set({ ...this.server(), variables: this.server().variables.map((existing, at) => (at === index ? entry : existing)) });
  }

  protected removeAt(index: number): void {
    this.server.set({ ...this.server(), variables: this.server().variables.filter((_entry, at) => at !== index) });
  }

  protected addOne(): void {
    this.server.set({ ...this.server(), variables: [...this.server().variables, variable("", false)] });
  }

  protected addUndescribed(): void {
    this.server.set({ ...this.server(), variables: [...this.server().variables, ...this.undescribed().map((name) => variable(name, false))] });
  }
}

/** One server in the editor: its name, where it runs, and what it needs. */
@Component({
  selector: "app-mcp-server-editor",
  imports: [MatButtonModule, MatButtonToggleModule, MatFormFieldModule, MatInputModule, Icon, McpRemoteFields, McpLocalFields, McpVariables],
  template: `
    <div class="row">
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Server name</mat-label>
        <input matInput required maxlength="64" placeholder="warehouse" [value]="server().name" (input)="patch({ name: value($event) })" />
      </mat-form-field>
      <mat-button-toggle-group aria-label="Where the server runs" hideSingleSelectionIndicator [value]="server().kind" (change)="setKind($event.value)">
        <mat-button-toggle value="remote">Online service</mat-button-toggle>
        <mat-button-toggle value="local">Program on the PC</mat-button-toggle>
      </mat-button-toggle-group>
      <span class="spacer"></span>
      <button mat-button type="button" class="danger" [hidden]="!removable()" (click)="remove.emit()"><app-icon name="delete" />Remove server</button>
    </div>
    @if (server().kind === "remote") {
      <app-mcp-remote-fields [(server)]="server" />
    } @else {
      <app-mcp-local-fields [(server)]="server" />
    }
    <app-mcp-variables [(server)]="server" />
    @if (problems().length > 0) {
      <ul class="problem" role="status">
        @for (problem of problems(); track $index) {
          <li>{{ problem.message }}</li>
        }
      </ul>
    }
  `,
  styles: `
    ul.problem {
      margin: 0;
      padding-left: 2rem;
    }
  `,
  host: { class: "card stack" }
})
export class McpServerEditor {
  public readonly server = model.required<ServerForm>();
  /** What's wrong with this server, shown once the publisher has typed something. */
  public readonly problems = input.required<readonly FormProblem[]>();
  public readonly removable = input.required<boolean>();
  public readonly remove = output();

  protected readonly value = valueOf;

  protected patch(changes: Partial<ServerForm>): void {
    this.server.set({ ...this.server(), ...changes });
  }

  protected setKind(kind: unknown): void {
    if (kind === "remote" || kind === "local") {
      this.patch({ kind });
    }
  }
}

/** What people will see before installing, and the mcp.json the form publishes, as the publisher types. */
@Component({
  selector: "app-mcp-preview",
  imports: [WorksInList, McpServerFacts],
  template: `
    <h2>Preview</h2>
    @if (trust(); as copy) {
      <p class="row">
        <span [class]="copy.badge">{{ copy.label }}</span> {{ copy.summary }}
      </p>
    }
    <app-works-in [hasSkills]="false" [transports]="transports()" />
    @for (facts of facts(); track $index) {
      <app-mcp-server-facts [server]="facts" />
    }
    <details class="technical" open>
      <summary>mcp.json</summary>
      <pre><code>{{ json() }}</code></pre>
    </details>
  `,
  styles: `
    :host {
      display: grid;
      gap: 1rem;
      align-content: start;
    }
    h2,
    p {
      margin: 0;
    }
    pre {
      margin: 0.5rem 0;
      overflow-x: auto;
      font-size: 0.8rem;
    }
  `
})
export class McpPreview {
  public readonly servers = input.required<readonly ServerForm[]>();

  protected readonly facts = computed(() => this.servers().map(factsOf));
  protected readonly transports = computed(() => [...new Set(this.servers().map(transportOf))]);
  /** Only a local server's tier is certain here; whether an address is internal is the marketplace's call. */
  protected readonly trust = computed(() => (this.facts().some((server) => server.transport === "stdio") ? trustCopy("local", this.facts()) : null));
  protected readonly json = computed(() => mcpJsonText(this.servers()));
}
