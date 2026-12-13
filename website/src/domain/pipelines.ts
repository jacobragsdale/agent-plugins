/* Copy-paste CI pipeline templates for Git-managed team repositories. */

type PipelineSystem = "azure-devops" | "jenkins" | "github-actions" | "gitlab-ci";

interface PipelineInfo {
  readonly id: PipelineSystem;
  readonly label: string;
  readonly file: string;
  readonly language: "yaml" | "bash";
  readonly secret: string;
}

interface PipelineOptions {
  readonly namespace: string;
  readonly marketplace: string;
  readonly branch?: string;
}

const pipelineSystems: readonly PipelineInfo[] = [
  {
    file: "azure-pipelines.yml",
    id: "azure-devops",
    label: "Azure DevOps",
    language: "yaml",
    secret: "a secret pipeline variable named AGENT_PLUGINS_TOKEN",
  },
  {
    file: "Jenkinsfile",
    id: "jenkins",
    label: "Jenkins",
    language: "bash",
    secret: "a Secret text credential with the ID agent-plugins-token",
  },
  {
    file: ".github/workflows/agent-plugins.yml",
    id: "github-actions",
    label: "GitHub Actions",
    language: "yaml",
    secret: "a repository secret named AGENT_PLUGINS_TOKEN",
  },
  {
    file: ".gitlab-ci.yml",
    id: "gitlab-ci",
    label: "GitLab CI",
    language: "yaml",
    secret: "a masked CI/CD variable named AGENT_PLUGINS_TOKEN, protected to main",
  },
];

function installCli(marketplace: string): string {
  return `curl -fsSL "${marketplace}/downloads/linux-x64/agent-plugins" -o agent-plugins && chmod +x agent-plugins`;
}

function azureSnippet(marketplace: string, namespace: string, branch: string): string {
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
  - script: ${installCli(marketplace)}
    displayName: Install agent-plugins
  - script: ./agent-plugins validate --repo .
    displayName: Validate packages
    condition: eq(variables['Build.Reason'], 'PullRequest')
  - script: ./agent-plugins publish-repo . --namespace ${namespace}
    displayName: Publish to ${namespace}
    condition: and(succeeded(), ne(variables['Build.Reason'], 'PullRequest'), eq(variables['Build.SourceBranch'], 'refs/heads/${branch}'))
    env:
      AGENT_PLUGINS_TOKEN: $(AGENT_PLUGINS_TOKEN)
`;
}

function jenkinsSnippet(marketplace: string, namespace: string, branch: string): string {
  return `pipeline {
  agent any
  environment {
    AGENT_PLUGINS_MARKETPLACE_URL = '${marketplace}'
  }
  stages {
    stage('Install agent-plugins') {
      steps {
        sh '${installCli(marketplace)}'
      }
    }
    stage('Validate') {
      when { changeRequest() }
      steps {
        sh './agent-plugins validate --repo .'
      }
    }
    stage('Publish') {
      when { branch '${branch}' }
      environment {
        AGENT_PLUGINS_TOKEN = credentials('agent-plugins-token')
      }
      steps {
        sh './agent-plugins publish-repo . --namespace ${namespace}'
      }
    }
  }
}
`;
}

function githubSnippet(marketplace: string, namespace: string, branch: string): string {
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
        run: ${installCli(marketplace)}
      - name: Validate packages
        if: github.event_name == 'pull_request'
        run: ./agent-plugins validate --repo .
      - name: Publish to ${namespace}
        if: github.event_name == 'push' && github.ref == 'refs/heads/${branch}'
        run: ./agent-plugins publish-repo . --namespace ${namespace}
        env:
          AGENT_PLUGINS_TOKEN: \${{ secrets.AGENT_PLUGINS_TOKEN }}
`;
}

function gitlabSnippet(marketplace: string, namespace: string, branch: string): string {
  return `variables:
  AGENT_PLUGINS_MARKETPLACE_URL: ${marketplace}

default:
  before_script:
    - ${installCli(marketplace)}

validate:
  stage: test
  script:
    - ./agent-plugins validate --repo .
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"

publish:
  stage: deploy
  script:
    - ./agent-plugins publish-repo . --namespace ${namespace}
  rules:
    - if: $CI_COMMIT_BRANCH == "${branch}"
`;
}

function pipelineSnippet(system: PipelineSystem, options: PipelineOptions): string {
  const marketplace = options.marketplace.replace(/\/+$/u, "");
  const branch = options.branch ?? "main";
  const { namespace } = options;
  if (system === "azure-devops") {
    return azureSnippet(marketplace, namespace, branch);
  }
  if (system === "jenkins") {
    return jenkinsSnippet(marketplace, namespace, branch);
  }
  return system === "github-actions"
    ? githubSnippet(marketplace, namespace, branch)
    : gitlabSnippet(marketplace, namespace, branch);
}

export { pipelineSnippet, pipelineSystems };
export type { PipelineInfo, PipelineOptions, PipelineSystem };
