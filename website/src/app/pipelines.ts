// Copy-paste CI pipelines for Git-managed packages. Pure functions, covered by pipelines.spec.ts.

export type PipelineSystem = "azure-devops" | "jenkins" | "github-actions" | "gitlab-ci";

export interface PipelineInfo {
  readonly id: PipelineSystem;
  readonly label: string;
  /** Where the snippet goes in the repository. */
  readonly file: string;
  /** Where the token goes, in the system's own words. */
  readonly secret: string;
}

export const pipelineSystems: readonly PipelineInfo[] = [
  { id: "azure-devops", label: "Azure DevOps", file: "azure-pipelines.yml", secret: "a secret pipeline variable named AGENT_PLUGINS_TOKEN" },
  { id: "jenkins", label: "Jenkins", file: "Jenkinsfile", secret: "a Secret text credential with the ID agent-plugins-token" },
  { id: "github-actions", label: "GitHub Actions", file: ".github/workflows/agent-plugins.yml", secret: "a repository secret named AGENT_PLUGINS_TOKEN" },
  { id: "gitlab-ci", label: "GitLab CI", file: ".gitlab-ci.yml", secret: "a masked CI/CD variable named AGENT_PLUGINS_TOKEN, protected to main" }
];

export interface PipelineOptions {
  /** The team's namespace, which `publish-repo` publishes to. */
  readonly namespace: string;
  /** The marketplace's address, such as `https://marketplace.contoso.internal`. */
  readonly marketplace: string;
  /** The branch whose merges publish. */
  readonly branch?: string;
}

/** Downloads the standalone Linux CLI from the marketplace this pipeline publishes to. */
function install(marketplace: string): string {
  return `curl -fsSL "${marketplace}/downloads/linux-x64/agent-plugins" -o agent-plugins && chmod +x agent-plugins`;
}

const validate = "./agent-plugins validate --repo .";

function publish(namespace: string): string {
  return `./agent-plugins publish-repo . --namespace ${namespace}`;
}

/**
 * A pipeline that validates on every pull request (no credentials needed) and publishes on merges to the
 * main branch with the team's `ap_pub_` token in `AGENT_PLUGINS_TOKEN`.
 */
export function pipelineSnippet(system: PipelineSystem, options: PipelineOptions): string {
  const marketplace = options.marketplace.replace(/\/+$/u, "");
  const branch = options.branch ?? "main";
  const { namespace } = options;
  switch (system) {
    case "azure-devops":
      return `trigger:
  branches:
    include: [${branch}]
pr:
  branches:
    include: ["*"]

pool:
  vmImage: ubuntu-latest

variables:
  AGENT_PLUGINS_MARKETPLACE_URL: ${marketplace}

steps:
  - script: ${install(marketplace)}
    displayName: Install agent-plugins
  - script: ${validate}
    displayName: Validate packages
    condition: eq(variables['Build.Reason'], 'PullRequest')
  - script: ${publish(namespace)}
    displayName: Publish to ${namespace}
    condition: and(succeeded(), ne(variables['Build.Reason'], 'PullRequest'), eq(variables['Build.SourceBranch'], 'refs/heads/${branch}'))
    env:
      AGENT_PLUGINS_TOKEN: $(AGENT_PLUGINS_TOKEN)
`;
    case "jenkins":
      return `pipeline {
  agent any
  environment {
    AGENT_PLUGINS_MARKETPLACE_URL = '${marketplace}'
  }
  stages {
    stage('Install agent-plugins') {
      steps {
        sh '${install(marketplace)}'
      }
    }
    stage('Validate') {
      when { changeRequest() }
      steps {
        sh '${validate}'
      }
    }
    stage('Publish') {
      when { branch '${branch}' }
      environment {
        AGENT_PLUGINS_TOKEN = credentials('agent-plugins-token')
      }
      steps {
        sh '${publish(namespace)}'
      }
    }
  }
}
`;
    case "github-actions":
      return `name: Agent Plugins

on:
  pull_request:
  push:
    branches: [${branch}]

env:
  AGENT_PLUGINS_MARKETPLACE_URL: ${marketplace}

jobs:
  agent-plugins:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install agent-plugins
        run: ${install(marketplace)}
      - name: Validate packages
        if: github.event_name == 'pull_request'
        run: ${validate}
      - name: Publish to ${namespace}
        if: github.event_name == 'push' && github.ref == 'refs/heads/${branch}'
        run: ${publish(namespace)}
        env:
          AGENT_PLUGINS_TOKEN: \${{ secrets.AGENT_PLUGINS_TOKEN }}
`;
    case "gitlab-ci":
      return `variables:
  AGENT_PLUGINS_MARKETPLACE_URL: ${marketplace}

default:
  before_script:
    - ${install(marketplace)}

validate:
  stage: test
  script:
    - ${validate}
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"

publish:
  stage: deploy
  # AGENT_PLUGINS_TOKEN comes from a masked CI/CD variable protected to ${branch}, so merge requests never see it.
  script:
    - ${publish(namespace)}
  rules:
    - if: $CI_COMMIT_BRANCH == "${branch}"
`;
  }
}
