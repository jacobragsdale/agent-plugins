/* Team CI & scoped tokens page (/teams/$ns/ci): show-once secret creation, token table, and 4-platform pipeline snippets. */

import {
  Alert,
  AlertDescription,
  AlertTitle,
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  CopyButton,
  DateTime,
  ErrorAlert,
  Input,
  Label,
  Page,
  QueryState,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  TypographyInlineCode,
} from "@basis/ui";
import { CodeView } from "@basis/ui/markdown";
import { useQueryClient } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import {
  getTokensQueryKey,
  useCreateToken,
  useRevokeToken,
  useTeam,
  useTokens,
} from "#api/client.ts";
import { runAsync } from "#domain/async.ts";
import { pipelineSnippet, pipelineSystems } from "#domain/pipelines.ts";
import type { PipelineSystem } from "#domain/pipelines.ts";

function TeamPipelineCard({ namespace }: { readonly namespace: string }): ReactElement {
  const [system, setSystem] = useState<PipelineSystem>("azure-devops");
  const marketplaceOrigin = globalThis.location?.origin ?? "https://marketplace.contoso.internal";

  return (
    <Card>
      <CardHeader>
        <CardTitle>Pipeline configuration</CardTitle>
      </CardHeader>
      <CardContent>
        <Tabs
          value={system}
          onValueChange={(next) => {
            if (
              next === "azure-devops" ||
              next === "jenkins" ||
              next === "github-actions" ||
              next === "gitlab-ci"
            ) {
              setSystem(next);
            }
          }}
        >
          <TabsList variant="line">
            {pipelineSystems.map((info) => (
              <TabsTrigger key={info.id} value={info.id}>
                {info.label}
              </TabsTrigger>
            ))}
          </TabsList>
          {pipelineSystems.map((info) => (
            <TabsContent key={info.id} value={info.id}>
              <div className="space-y-3 pt-4">
                <p className="text-sm text-muted-foreground">
                  Save as <TypographyInlineCode>{info.file}</TypographyInlineCode> and store the
                  token in {info.secret}.
                </p>
                <CodeView
                  code={pipelineSnippet(info.id, {
                    marketplace: marketplaceOrigin,
                    namespace,
                  })}
                  language={info.language}
                  label={`${info.label} pipeline configuration`}
                />
              </div>
            </TabsContent>
          ))}
        </Tabs>
      </CardContent>
    </Card>
  );
}

function TeamTokensCard({
  namespace,
  onCreated,
  onError,
}: {
  readonly namespace: string;
  readonly onCreated: (secret: string) => void;
  readonly onError: (error: unknown) => void;
}): ReactElement {
  const queryClient = useQueryClient();
  const tokensQuery = useTokens({ namespace }, { query: { enabled: namespace !== "" } });
  const createToken = useCreateToken();
  const revokeToken = useRevokeToken();
  const [tokenName, setTokenName] = useState("");

  const handleCreate = async (): Promise<void> => {
    onError(null);
    try {
      const created = await createToken.mutateAsync({
        data: {
          bundle: null,
          expiresAt: null,
          name: tokenName.trim(),
          namespace,
          scope: "publish",
        },
      });
      onCreated(created.data.token);
      setTokenName("");
      await queryClient.invalidateQueries({ queryKey: getTokensQueryKey({ namespace }) });
    } catch (error: unknown) {
      onError(error);
    }
  };

  const handleRevoke = async (id: number): Promise<void> => {
    onError(null);
    try {
      await revokeToken.mutateAsync({ id });
      await queryClient.invalidateQueries({ queryKey: getTokensQueryKey({ namespace }) });
    } catch (error: unknown) {
      onError(error);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Scoped publish tokens</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-4">
          <div className="flex flex-wrap items-end gap-2">
            <div className="space-y-1">
              <Label htmlFor="token-name">Token label</Label>
              <Input
                id="token-name"
                value={tokenName}
                onChange={(event) => {
                  setTokenName(event.target.value);
                }}
                placeholder="Azure Pipelines CI"
              />
            </div>
            <Button
              type="button"
              size="sm"
              disabled={createToken.isPending || tokenName.trim() === ""}
              onClick={() => {
                runAsync(handleCreate);
              }}
            >
              Create publish token
            </Button>
          </div>
          <QueryState query={tokensQuery} isEmpty={() => false}>
            {(result) => (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Name</TableHead>
                    <TableHead>Prefix</TableHead>
                    <TableHead>Scope</TableHead>
                    <TableHead>Last used</TableHead>
                    <TableHead>Actions</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {result.data.map((token) => (
                    <TableRow key={token.id}>
                      <TableCell>
                        <span className="font-medium">{token.name}</span>
                      </TableCell>
                      <TableCell>
                        <span className="font-mono text-xs">{token.prefix}…</span>
                      </TableCell>
                      <TableCell>
                        <Badge variant="outline">{token.scope}</Badge>
                      </TableCell>
                      <TableCell>
                        {token.lastUsedAt === null ? (
                          "—"
                        ) : (
                          <DateTime value={token.lastUsedAt} show="date" />
                        )}
                      </TableCell>
                      <TableCell>
                        {token.revokedAt === null ? (
                          <Button
                            type="button"
                            variant="destructive"
                            size="xs"
                            onClick={() => {
                              runAsync(async () => handleRevoke(token.id));
                            }}
                          >
                            Revoke
                          </Button>
                        ) : (
                          <Badge variant="secondary">Revoked</Badge>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )}
          </QueryState>
        </div>
      </CardContent>
    </Card>
  );
}

function TeamCiPage(): ReactElement {
  const { ns } = useParams({ strict: false });
  const namespace = typeof ns === "string" ? ns : "";
  const teamQuery = useTeam(namespace, { query: { enabled: namespace !== "" } });
  const [createdSecret, setCreatedSecret] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);

  return (
    <Page
      eyebrow={namespace}
      title={`CI & tokens · ${teamQuery.data?.data.displayName ?? namespace}`}
      breadcrumb="CI & tokens"
      description="Create scoped publish tokens and copy ready-to-run CI pipelines for this team."
    >
      <div className="space-y-6">
        {actionError !== null && <ErrorAlert error={actionError} />}
        {createdSecret !== null && (
          <Alert>
            <AlertTitle>Copy your new token now — it will not be shown again</AlertTitle>
            <AlertDescription>
              <div className="mt-2 flex items-center justify-between gap-2 rounded-md border border-edge bg-muted px-3 py-2">
                <TypographyInlineCode>{createdSecret}</TypographyInlineCode>
                <CopyButton
                  value={createdSecret}
                  label="Copy secret token"
                  variant="outline"
                  size="xs"
                />
              </div>
            </AlertDescription>
          </Alert>
        )}
        <TeamTokensCard
          namespace={namespace}
          onCreated={setCreatedSecret}
          onError={setActionError}
        />
        <TeamPipelineCard namespace={namespace} />
      </div>
    </Page>
  );
}

export { TeamCiPage };
