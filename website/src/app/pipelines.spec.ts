import { pipelineSnippet, pipelineSystems } from "./pipelines";

const options = { namespace: "data-team", marketplace: "https://marketplace.contoso.internal/" };

describe("pipelineSnippet", () => {
  it("validates pull requests and publishes the team's namespace on main, in every system", () => {
    for (const system of pipelineSystems) {
      const snippet = pipelineSnippet(system.id, options);
      expect(snippet, system.label).toContain("agent-plugins validate --repo .");
      expect(snippet, system.label).toContain("agent-plugins publish-repo . --namespace data-team");
      expect(snippet, system.label).toContain("AGENT_PLUGINS_TOKEN");
      expect(snippet, system.label).toContain("https://marketplace.contoso.internal/downloads/linux-x64/agent-plugins");
      expect(snippet, system.label).not.toContain("internal//downloads");
      expect(snippet, system.label).not.toMatch(/ap_pub_/u);
    }
  });

  it("reads the token from each system's own secret store", () => {
    expect(pipelineSnippet("github-actions", options)).toContain("${{ secrets.AGENT_PLUGINS_TOKEN }}");
    expect(pipelineSnippet("azure-devops", options)).toContain("AGENT_PLUGINS_TOKEN: $(AGENT_PLUGINS_TOKEN)");
    expect(pipelineSnippet("jenkins", options)).toContain("credentials('agent-plugins-token')");
    expect(pipelineSnippet("gitlab-ci", options)).toContain('$CI_COMMIT_BRANCH == "main"');
  });

  it("only gives the token to the publish step", () => {
    const github = pipelineSnippet("github-actions", options);
    expect(github.indexOf("secrets.AGENT_PLUGINS_TOKEN")).toBeGreaterThan(github.indexOf("publish-repo"));
    const jenkins = pipelineSnippet("jenkins", options);
    expect(jenkins.indexOf("credentials(")).toBeGreaterThan(jenkins.indexOf("stage('Publish')"));
  });

  it("follows another branch when asked", () => {
    expect(pipelineSnippet("github-actions", { ...options, branch: "trunk" })).toContain("refs/heads/trunk");
    expect(pipelineSnippet("azure-devops", { ...options, branch: "trunk" })).toContain("include: [trunk]");
  });
});
