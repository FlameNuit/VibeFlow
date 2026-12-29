#!/usr/bin/env python3
"""Builds assets/nodes/catalog.json: descriptors of the nodes supported by this build.

Sources (read-only):
  - assets/marketplaces/agentflowsv2/*.json (Apache-2.0 templates): full inputParams of the Agent Flows nodes
  - PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM/ANNEXES/noeuds.json: current versions, labels, descriptions, input lists
Patches below complete the parameters that the templates do not contain (newer node versions,
Execute Flow) and enrich chat model / embedding inputs (defaults, optional, additionalParams).

Usage: python scripts/gen_node_catalog.py   (from the VibeFlow root)
"""
import glob
import json
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
ANNEX = ROOT.parent / "PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM" / "ANNEXES" / "noeuds.json"
OUT = ROOT / "assets" / "nodes" / "catalog.json"

AGENTFLOW_COLORS = {
    "startAgentflow": "#7EE787", "llmAgentflow": "#64B5F6", "agentAgentflow": "#4DD0E1", "conditionAgentflow": "#FFB938",
    "conditionAgentAgentflow": "#ff8fab", "humanInputAgentflow": "#6E6EFD", "loopAgentflow": "#FFA07A",
    "iterationAgentflow": "#9C89B8", "directReplyAgentflow": "#4DDBBB", "customFunctionAgentflow": "#E4B7FF",
    "toolAgentflow": "#d4a373", "retrieverAgentflow": "#b8bedd", "httpAgentflow": "#FF7F7F",
    "executeFlowAgentflow": "#a3b18a", "stickyNoteAgentflow": "#fee440",
}

STRIP = {"id", "display"}


def clean_param(p):
    q = {k: v for k, v in p.items() if k not in STRIP}
    if isinstance(q.get("array"), list):
        q["array"] = [clean_param(x) for x in q["array"]]
    return q


def memory_params(prefix, show_key):
    return [
        {"label": "Enable Memory", "name": f"{prefix}EnableMemory", "type": "boolean", "description": "Enable memory for the conversation thread", "default": True, "optional": True},
        {"label": "Memory Type", "name": f"{prefix}MemoryType", "type": "options", "options": [
            {"label": "All Messages", "name": "allMessages", "description": "Retrieve all messages from the conversation"},
            {"label": "Window Size", "name": "windowSize", "description": "Uses a fixed window size to surface the last N messages"},
            {"label": "Conversation Summary", "name": "conversationSummary", "description": "Summarizes the whole conversation"},
            {"label": "Conversation Summary Buffer", "name": "conversationSummaryBuffer", "description": "Summarize conversations once token limit is reached. Default to 2000"},
        ], "optional": True, "default": "allMessages", "show": {f"{prefix}EnableMemory": True}},
        {"label": "Window Size", "name": f"{prefix}MemoryWindowSize", "type": "number", "default": "20", "description": "Uses a fixed window size to surface the last N messages", "show": {f"{prefix}MemoryType": "windowSize"}},
        {"label": "Max Token Limit", "name": f"{prefix}MemoryMaxTokenLimit", "type": "number", "default": "2000", "description": "Summarize conversations once token limit is reached. Default to 2000", "show": {f"{prefix}MemoryType": "conversationSummaryBuffer"}},
    ]


def update_state(prefix):
    return {"label": "Update Flow State", "name": f"{prefix}UpdateState", "description": "Update runtime state during the execution of the workflow", "type": "array", "optional": True, "acceptVariable": True, "array": [
        {"label": "Key", "name": "key", "type": "asyncOptions", "loadMethod": "listRuntimeStateKeys", "freeSolo": True},
        {"label": "Value", "name": "value", "type": "string", "acceptVariable": True, "acceptNodeOutputAsVariable": True},
    ]}


EXECUTE_FLOW_INPUTS = [
    {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["chatflowApi"], "optional": True},
    {"label": "Select Flow", "name": "executeFlowSelectedFlow", "type": "asyncOptions", "loadMethod": "listFlows"},
    {"label": "Input", "name": "executeFlowInput", "type": "string", "rows": 4, "acceptVariable": True},
    {"label": "Override Config", "name": "executeFlowOverrideConfig", "description": "Override the config passed to the flow", "type": "json", "optional": True},
    {"label": "Base URL", "name": "executeFlowBaseURL", "type": "string", "description": "Base URL of the server. Defaults to the URL of this instance", "placeholder": "http://127.0.0.1:3011", "optional": True},
    {"label": "Return Response As", "name": "executeFlowReturnResponseAs", "type": "options", "options": [
        {"label": "User Message", "name": "userMessage"}, {"label": "Assistant Message", "name": "assistantMessage"}], "default": "userMessage"},
    update_state("executeFlow"),
]


def patch_agentflow(name, params):
    names = [p["name"] for p in params]
    if name == "conditionAgentAgentflow" and "conditionAgentEnableMemory" not in names:
        idx = names.index("conditionAgentScenarios") + 1 if "conditionAgentScenarios" in names else len(params)
        params[idx:idx] = memory_params("conditionAgent", "conditionAgentEnableMemory")
    if name == "loopAgentflow" and "fallbackMessage" not in names:
        params.append({"label": "Fallback Message", "name": "fallbackMessage", "type": "string", "description": "Message to display if the loop count is exceeded", "placeholder": "Enter your fallback message here", "rows": 4, "acceptVariable": True, "optional": True})
        params.append(update_state("loop"))
    if name == "customFunctionAgentflow" and "customFunctionUpdateState" not in names:
        params.append(update_state("customFunction"))
    if name == "retrieverAgentflow" and "retrieverUpdateState" not in names:
        params.append(update_state("retriever"))
    if name == "toolAgentflow" and "toolUpdateState" not in names:
        params.append(update_state("tool"))
    if name == "llmAgentflow" and "llmUpdateState" not in names:
        params.append(update_state("llm"))
    return params


# ------------------------------------------------------------------ chat models / embeddings

COMMON = {
    "temperature": {"default": 0.9, "step": 0.1, "optional": True},
    "streaming": {"default": True, "optional": True, "additionalParams": True},
    "allowImageUploads": {"default": False, "optional": True, "description": "Allow image input. Refer to the docs for more details."},
    "maxTokens": {"step": 1, "optional": True, "additionalParams": True},
    "maxOutputTokens": {"step": 1, "optional": True, "additionalParams": True},
    "maxTokensToSample": {"step": 1, "optional": True, "additionalParams": True},
    "topP": {"step": 0.1, "optional": True, "additionalParams": True},
    "topK": {"step": 1, "optional": True, "additionalParams": True},
    "frequencyPenalty": {"step": 0.1, "optional": True, "additionalParams": True},
    "presencePenalty": {"step": 0.1, "optional": True, "additionalParams": True},
    "timeout": {"step": 1, "optional": True, "additionalParams": True},
    "basepath": {"optional": True, "additionalParams": True},
    "basePath": {"optional": False},
    "baseOptions": {"optional": True, "additionalParams": True},
    "stopSequence": {"optional": True, "additionalParams": True, "description": "List of stop words to use when generating. Use comma to separate multiple stop words."},
    "strictToolCalling": {"optional": True, "additionalParams": True},
    "customModelName": {"optional": True, "description": "Custom model name to use. If provided, it will override the model selected"},
    "budgetTokens": {"step": 1, "optional": True, "additionalParams": True, "show": {"extendedThinking": True}},
    "extendedThinking": {"optional": True, "additionalParams": True},
    "thinkingBudget": {"step": 1, "optional": True, "additionalParams": True},
    "overrideEndpoint": {"optional": True, "additionalParams": True},
    "randomSeed": {"step": 1, "optional": True, "additionalParams": True},
    "safeMode": {"optional": True, "additionalParams": True},
    "proxyUrl": {"optional": True, "additionalParams": True},
    "thinking": {"optional": True, "additionalParams": True},
}

OLLAMA = {
    "baseUrl": {"default": "http://localhost:11434"},
    "modelName": {"placeholder": "llama3.2"},
    "think": {"optional": True, "additionalParams": True, "description": "Enable thinking mode for reasoning models"},
    "jsonMode": {"optional": True, "additionalParams": True, "description": "Coerces model outputs to only return JSON. Specify in the system prompt to return JSON."},
    "keepAlive": {"default": "5m", "optional": True, "additionalParams": True, "description": "How long to keep connection alive. A duration string (such as \"10m\" or \"24h\")"},
}
OLLAMA_NUMERIC = ["mirostat", "mirostatEta", "mirostatTau", "numCtx", "numGpu", "numThread", "repeatLastN", "repeatPenalty", "tfsZ"]

DEFAULT_MODELS = {
    "chatOpenAI": "gpt-4o-mini", "azureChatOpenAI": "gpt-4o-mini", "chatAnthropic": "claude-sonnet-4-5",
    "chatGoogleGenerativeAI": "gemini-2.5-flash", "chatMistralAI": "mistral-small-latest", "groqChat": "llama-3.3-70b-versatile",
    "chatDeepseek": "deepseek-chat", "chatCerebras": "llama3.1-8b", "chatPerplexity": "sonar",
}

SKIP_INPUTS = {"cache", "safetySettings", "harmCategory", "harmBlockThreshold", "useMMap", "tasktype",
               # Settings that change nothing here, or whose effect could not be verified (TD-LLM-01).
               "logprobs", "n", "penaltyScore", "maxRetries", "maxConcurrency"}

CHAT_MODELS = "chatOpenAI chatOpenAICustom azureChatOpenAI chatOllama chatAnthropic chatGoogleGenerativeAI chatOpenRouter chatDeepseek groqChat chatMistralAI chatTogetherAI chatFireworks chatXAI chatCerebras chatSambanova chatNvidiaNIM chatLitellm chatLocalAI chatPerplexity chatCometAPI chatAlibabaTongyi chatCohere chatHuggingFace chatCloudflareWorkersAI chatBaiduWenxin chatNemoGuardrails chatIBMWatsonx chatGoogleVertexAI awsChatBedrock".split()
EMBEDDINGS = ("openAIEmbeddings openAIEmbeddingsCustom ollamaEmbedding googleGenerativeAiEmbeddings azureOpenAIEmbeddings cohereEmbeddings "
              "jinaEmbeddings localAIEmbeddings mistralAIEmbeddings togetherAIEmbedding voyageAIEmbeddings huggingFaceInferenceEmbeddings ibmEmbedding "
              "baiduQianfanEmbeddings AWSBedrockEmbeddings googlevertexaiEmbeddings").split()

AWS_REGIONS = "af-south-1 ap-east-1 ap-east-2 ap-northeast-1 ap-northeast-2 ap-northeast-3 ap-south-1 ap-south-2 ap-southeast-1 ap-southeast-2 ap-southeast-3 ap-southeast-4 ap-southeast-5 ap-southeast-6 ap-southeast-7 ca-central-1 ca-west-1 cn-north-1 cn-northwest-1 eu-central-1 eu-central-2 eu-north-1 eu-south-1 eu-south-2 eu-west-1 eu-west-2 eu-west-3 il-central-1 me-central-1 me-south-1 mx-central-1 sa-east-1 us-east-1 us-east-2 us-gov-east-1 us-gov-west-1 us-west-1 us-west-2".split()
VERTEX_REGIONS = "global us-east1 us-east4 us-central1 us-west1 europe-west4 europe-west1 europe-west3 europe-west2 asia-east1 asia-southeast1 asia-northeast1 asia-south1 australia-southeast1 southamerica-east1 africa-south1 asia-east2 asia-northeast2 asia-northeast3 asia-south2 asia-southeast2 australia-southeast2 europe-central2 europe-north1 europe-north2 europe-southwest1 europe-west10 europe-west12 europe-west6 europe-west8 europe-west9 me-central1 me-central2 me-west1 northamerica-northeast1 northamerica-northeast2 northamerica-south1 southamerica-west1 us-east5 us-south1 us-west2 us-west3 us-west4".split()


def region(names, default):
    return {"label": "Region", "name": "region", "type": "options", "default": default, "options": [{"label": n, "name": n} for n in names]}


INPUT_TYPES = {"type": "options", "optional": True, "options": [{"label": n, "name": n} for n in ("search_document", "search_query", "classification", "clustering")]}
ADVANCED = {"optional": True, "additionalParams": True}
HOST = {"label": "Custom Endpoint Host", **ADVANCED}
# Settings of one node, over those of COMMON. An input that the annex does not have is added at the end.
CLOUD = {
    "chatCohere": {"modelName": {"default": "command-r7b-12-2024"}},
    "chatHuggingFace": {
        "model": {"placeholder": "deepseek-ai/DeepSeek-V3.2-Exp:novita", "description": "A provider may follow the name, after a colon"},
        "endpoint": {**ADVANCED, "placeholder": "https://xyz.eu-west-1.aws.endpoints.huggingface.cloud", "description": "Address of a dedicated endpoint. Empty: the Inference Providers of Hugging Face."},
        "hfTopK": {"step": 1, **ADVANCED},
        "stop": {**ADVANCED, "placeholder": "AI assistant:", "description": "Stop words, separated by commas"},
    },
    "chatCloudflareWorkersAI": {
        "model": {"default": "@cf/meta/llama-3.1-8b-instruct-fast"},
        "baseUrl": {**ADVANCED, "placeholder": "https://gateway.example.com/v1", "description": "Address of a gateway that speaks like OpenAI. Empty: Workers AI of the account."},
    },
    "chatBaiduWenxin": {
        "modelName": {"default": "ernie-4.5-turbo-32k"},
        "userId": {**ADVANCED, "description": "Identifier of the end user, given to Baidu"},
    },
    "chatNemoGuardrails": {
        "configurationId": {"description": "Configuration of the NeMo Guardrails server"},
        "baseUrl": {"placeholder": "http://localhost:8000"},
    },
    "chatIBMWatsonx": {"modelName": {"placeholder": "ibm/granite-3-3-8b-instruct"}},
    "chatGoogleVertexAI": {
        "region": region(VERTEX_REGIONS, "us-central1"),
        "modelName": {"default": "gemini-2.5-flash"},
        "thinkingBudget": {"description": "Tokens the model may use to think. 0 switches it off for the models that allow it."},
    },
    "awsChatBedrock": {
        "region": region(AWS_REGIONS, "us-east-1"),
        "model": {"default": "anthropic.claude-haiku-4-5-20251001-v1:0"},
        "customModel": {"label": "Custom Model ARN", "type": "string", **ADVANCED, "placeholder": "arn:aws:bedrock:us-east-1:123456:imported-model/my-model", "description": "Used instead of the model chosen"},
        "endpointHost": HOST,
        "max_tokens_to_sample": {"step": 1, **ADVANCED, "description": "Empty: the maximum of the model"},
        "latencyOptimized": {**ADVANCED, "description": "Only some models and regions have it"},
        "useGlobalEndpoint": {**ADVANCED, "description": "Lets AWS choose the region that answers"},
    },
    "azureOpenAIEmbeddings": {},
    "cohereEmbeddings": {"modelName": {"default": "embed-english-v3.0"}, "inputType": {**INPUT_TYPES, "default": "search_query"}},
    "jinaEmbeddings": {
        "modelName": {"default": "jina-embeddings-v3"},
        "modelDimensions": {"default": 1024, "step": 1},
        "allowLateChunking": {**ADVANCED, "description": "Each vector takes the neighbouring texts into account"},
    },
    "localAIEmbeddings": {"basePath": {"placeholder": "http://localhost:8080/v1"}, "modelName": {"placeholder": "text-embedding-ada-002"}},
    "mistralAIEmbeddings": {"modelName": {"default": "mistral-embed"}, "stripNewLines": {"default": True}},
    "togetherAIEmbedding": {"modelName": {"placeholder": "BAAI/bge-base-en-v1.5"}},
    "voyageAIEmbeddings": {"modelName": {"default": "voyage-3.5"}},
    "huggingFaceInferenceEmbeddings": {
        "modelName": {"optional": True, "placeholder": "sentence-transformers/all-MiniLM-L6-v2"},
        "endpoint": {**ADVANCED, "placeholder": "https://xyz.eu-west-1.aws.endpoints.huggingface.cloud", "description": "Address of a dedicated endpoint, used instead of the model"},
    },
    "ibmEmbedding": {"modelName": {"default": "ibm/slate-30m-english-rtrvr"}, "truncateInputTokens": {"step": 1, **ADVANCED}},
    "baiduQianfanEmbeddings": {"modelName": {"default": "bge-large-zh"}},
    "AWSBedrockEmbeddings": {
        "region": region(AWS_REGIONS, "us-east-1"),
        "model": {"default": "amazon.titan-embed-text-v2:0", "description": "Titan and Cohere models"},
        "customModel": {"label": "Custom Model Name", "type": "string", "optional": True},
        "endpointHost": HOST,
        "inputType": {**INPUT_TYPES, "label": "Cohere Input Type"},
    },
    "googlevertexaiEmbeddings": {"modelName": {"default": "text-embedding-005"}, "region": region(VERTEX_REGIONS, "us-central1")},
}


def model_inputs(node):
    out, seen = [], set()
    for label, name, typ in node["inputs"]:
        if name in SKIP_INPUTS or name in seen:
            continue
        seen.add(name)
        p = {"label": label, "name": name, "type": typ}
        if typ == "credential":
            p = {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": [node["credentials"]]}
            if node["name"] in ("chatOllama", "chatLocalAI", "chatLitellm", "localAIEmbeddings"):
                p["optional"] = True
        if typ == "asyncOptions":
            p["loadMethod"] = "listModels"
            p["freeSolo"] = True
            if node["name"] in DEFAULT_MODELS:
                p["default"] = DEFAULT_MODELS[node["name"]]
        p.update(COMMON.get(name, {}))
        if node["name"] == "chatOllama":
            p.update(OLLAMA.get(name, {}))
            if name in OLLAMA_NUMERIC:
                p.update({"step": 0.1 if name in ("mirostatEta", "mirostatTau", "repeatPenalty", "tfsZ") else 1, "optional": True, "additionalParams": True})
            if name in ("topP", "topK", "stop"):
                p.update({"optional": True, "additionalParams": True})
        if name in ("basePath",) and node["name"] in ("chatLitellm",):
            p["placeholder"] = "http://localhost:4000"
        if name in ("basePath",) and node["name"] in ("chatLocalAI",):
            p["placeholder"] = "http://localhost:8080/v1"
        if node["name"] == "ollamaEmbedding" and name == "baseUrl":
            p["default"] = "http://localhost:11434"
        if name == "encodingFormat":
            p["options"] = [{"label": "float", "name": "float"}, {"label": "base64", "name": "base64"}]
            p["optional"] = True
            p["additionalParams"] = True
        if name in ("stripNewLines", "batchSize", "dimensions", "numGpu", "numThread") and node["name"] in EMBEDDINGS:
            p["optional"] = True
            p["additionalParams"] = True
        if name == "thinkingLevel":
            p.update({**ADVANCED, "options": [{"label": n.capitalize(), "name": n} for n in ("LOW", "MEDIUM", "HIGH")],
                      "description": "For the Gemini 3 models. Used instead of the budget."})
        p.update(CLOUD.get(node["name"], {}).get(name, {}))
        if p["type"] == "options":
            p.pop("loadMethod", None)
            p.pop("freeSolo", None)
        out.append(p)
    added = [{"name": k, "type": "string", **v} for k, v in CLOUD.get(node["name"], {}).items() if k not in seen]
    out.extend(added)
    # The key and the region come first: the list of the models needs them.
    first = {"credential": 0, "region": 1}
    out.sort(key=lambda p: first.get(p["name"], 2))
    return out


# Agent inputs without an implementation in this build: not exposed rather than inert (TD-ENG-03, TD-RAG-02).
OAUTH2 = ["gmailOAuth2", "googleCalendarOAuth2", "googleDocsOAuth2", "googleDriveOAuth2", "googleSheetsOAuth2",
          "microsoftOutlookOAuth2", "microsoftTeamsOAuth2", "slackOAuth2"]
AGENT_HIDDEN = {"agentToolsBuiltInGemini", "agentToolsBuiltInAnthropic", "agentKnowledgeVSEmbeddings"}
AGENT_SKILLS = {
    "label": "Skills", "name": "agentSkills", "type": "array", "optional": True,
    "description": "Skills the agent can load on demand. Skills with scripts need the Bash tool.",
    "array": [{"label": "Skill", "name": "skill", "type": "asyncOptions", "loadMethod": "listSkills"}],
}

AGENT_MCP = {
    "label": "MCP Servers", "name": "agentMcpServers", "type": "array", "optional": True,
    "description": "Servers of the Model Context Protocol. Every chosen action becomes a tool of the agent.",
    "array": [
        {"label": "Server", "name": "agentSelectedMcpServer", "type": "asyncOptions", "loadMethod": "listMcpServers", "loadConfig": True},
        {"label": "Require Human Input", "name": "agentSelectedMcpRequiresHumanInput", "type": "boolean", "optional": True},
    ],
}
MCP_ACTIONS = {"label": "Available Actions", "name": "mcpActions", "type": "asyncMultiOptions", "loadMethod": "listActions",
               "description": "Read from the server. Only the chosen actions are given to the agent."}
HEADLESS = {"label": "Headless", "name": "headless", "type": "boolean", "optional": True, "description": "No visible browser window"}
MCP_SERVERS = [
    ("customMCP", "Custom MCP", "Any MCP server: a command of this computer, or an address", [
        {"label": "MCP Server Config", "name": "mcpServerConfig", "type": "code", "acceptVariable": True,
         "description": "JSON with command, args and env, or with url and headers. {{$vars.NAME}} reads a variable.",
         "codeExample": '{\n  "command": "npx",\n  "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/projects"]\n}',
         "placeholder": '{"url": "https://example.com/mcp", "headers": {"Authorization": "Bearer {{$vars.TOKEN}}"}}'}]),
    ("customMcpServerTool", "Custom MCP Server", "Authorized server of the Tools page", [
        {"label": "Custom MCP Server", "name": "mcpServerId", "type": "asyncOptions", "loadMethod": "listServers"}]),
    ("serenaMCP", "Serena", "Semantic code analysis and editing. Needs uv.", [
        {"label": "Project Path", "name": "projectPath", "type": "string", "optional": True, "description": "Default: the workspace of the conversation"}]),
    ("playwrightMCP", "Playwright", "Browser automation. Needs Node.js 18 or later.", [
        HEADLESS,
        {"label": "Browser", "name": "browser", "type": "options", "optional": True, "options": [
            {"label": b.capitalize(), "name": b} for b in ("chrome", "firefox", "webkit", "msedge")]}]),
    ("chromeDevToolsMCP", "Chrome DevTools", "Inspection, performance, network and console of Chrome. Needs Node.js 20 or later.", [
        HEADLESS,
        {"label": "Isolated", "name": "isolated", "type": "boolean", "optional": True, "description": "Temporary profile, deleted at the end"}]),
    ("slackMCP", "Slack MCP", "Channels, messages, threads and users of Slack. With a bot token the tools are built in; with an account they come from the MCP server of Slack.", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["slackApi", "slackOAuth2"]}]),
    ("braveSearchMCP", "Brave Search MCP", "Web, news, images, videos and places with Brave Search. Built in.", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["braveSearchApi"]}]),
    ("githubMCP", "Github MCP", "Repositories, issues, pull requests and code, with the MCP server hosted by GitHub", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["githubApi"]},
        {"label": "GitHub Enterprise URL", "name": "githubEnterpriseUrl", "type": "string", "optional": True, "additionalParams": True,
         "placeholder": "https://octocorp.ghe.com", "description": "Only for GitHub Enterprise Cloud with an address in ghe.com"}]),
    ("postgreSQLMCP", "PostgreSQL MCP", "Read-only SQL queries on a PostgreSQL database. Built in.", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["PostgresUrl"]}]),
    ("sequentialThinkingMCP", "Sequential Thinking MCP", "Helps the agent to solve a problem step by step. Built in.", []),
    ("browserlessMCP", "Browserless MCP", "Reads pages, takes screenshots and explores sites with the hosted browsers of Browserless", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["browserlessApi"]}]),
    ("pipedreamMCP", "Pipedream MCP", "Actions of thousands of applications, with the accounts connected in Pipedream. For critical actions, turn on Require Human Input.", [
        {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["pipedreamOAuthApi"]},
        {"label": "Environment", "name": "environment", "type": "options", "default": "development", "options": [
            {"label": "Development", "name": "development"}, {"label": "Production", "name": "production"}]},
        {"label": "App Slug", "name": "appSlug", "type": "string", "placeholder": "slack",
         "description": "Short name of the application, for example slack, gmail or notion. The list is on mcp.pipedream.com. Separate several names with commas."},
        {"label": "User ID", "name": "externalUserId", "type": "string", "acceptVariable": True, "placeholder": "{{$vars.user_email}}",
         "description": "Identifier of the person whose accounts are used: letters, digits and . _ @ + -. Accepts variables, for example {{$vars.user_email}} or {{$flow.sessionId}}."},
        {"label": "Tool Mode", "name": "toolMode", "type": "options", "default": "tools-only", "options": [{"label": "Tools only", "name": "tools-only"}]}]),
    ("teradataMCP", "Teradata MCP", "Your MCP server for Teradata, by its address", [
        {**{"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": ["teradataTD2Auth", "teradataBearerToken"]}, "optional": True,
         "description": "Needed when the server asks for an authentication"},
        {"label": "MCP Server URL", "name": "mcpUrl", "type": "string", "placeholder": "http://teradata-mcp-server:8001/mcp"},
        {"label": "Bearer Token", "name": "bearerToken", "type": "password", "optional": True, "description": "Used instead of the credential"}]),
]

def loader(name, label, description, *inputs):
    return (name, label, "Document Loaders", description, [
        *inputs,
        {"label": "Additional Metadata", "name": "metadata", "type": "json", "optional": True, "additionalParams": True,
         "description": "JSON object added to the metadata of every document"},
        {"label": "Omit Metadata Keys", "name": "omitMetadataKeys", "type": "string", "rows": 4, "optional": True, "additionalParams": True,
         "description": "Keys not to keep, separated by commas. * removes all of them, except the additional metadata.", "placeholder": "key1, key2"},
    ])


def file_input(label, name, types):
    return {"label": label, "name": name, "type": "file", "fileType": types}


def service(name, label, description, credentials, *inputs, needed=True):
    """Loader that reads a service: `services` of vibeflow-rag."""
    credential = {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": credentials}
    if not needed:
        credential["optional"] = True
    return loader(name, label, description, credential, *inputs)


PDF_USAGE = [{"label": "One document per page", "name": "perPage"}, {"label": "One document per file", "name": "perFile"}]
POINTER = {"label": "JSONL Pointer Extraction", "name": "pointerName", "type": "string", "optional": True, "placeholder": "key", "description": "Key of each line that holds the text. Empty: the whole line."}
CHUNK = [
    {"label": "Chunk Size", "name": "chunkSize", "type": "number", "default": 1000, "step": 1, "optional": True, "description": "Number of characters in each chunk"},
    {"label": "Chunk Overlap", "name": "chunkOverlap", "type": "number", "default": 200, "step": 1, "optional": True, "description": "Number of characters shared by two neighbouring chunks"},
]
RELATIVE_LINKS = {"label": "Get Relative Links Method", "name": "relativeLinksMethod", "type": "options", "optional": True, "description": "Also reads other pages of the same site", "options": [
    {"label": "Web Crawl", "name": "webCrawl", "description": "Follows the links of the pages"},
    {"label": "Scrape XML Sitemap", "name": "scrapeXMLSitemap", "description": "Reads sitemap.xml"}]}
LINKS_LIMIT = {"label": "Get Relative Links Limit", "name": "limit", "type": "number", "step": 1, "default": 10, "optional": True, "description": "Number of pages, 0 for all of them (1000 at most)",
               "show": {"relativeLinksMethod": ["webCrawl", "scrapeXMLSitemap"]}}
WAITS = [("Load", "load", "The page and its files are loaded"), ("DOM Content Loaded", "domcontentloaded", "The page is read, without waiting for its images")]
CODE = "c cobol cpp csharp elixir go haskell html java js kotlin latex lua markdown php powershell proto python rst ruby rust scala sol swift ts".split()
ENCODINGS = "gpt2 r50k_base p50k_base p50k_edit cl100k_base o200k_base".split()
DOC_TYPES = ".txt,.md,.html,.htm,.pdf,.docx,.xlsx,.xlsm,.pptx,.epub,.csv,.json,.jsonl,.xml,.yaml,.yml,.log,.sql,.py,.js,.ts,.rs,.java,.go,.c,.cpp,.cs,.php,.rb"
TOP_K = {"label": "Top K", "name": "topK", "type": "number", "default": 4, "step": 1, "optional": True, "description": "Number of chunks given by a search"}
MIN_SCORE = {"label": "Minimum Score", "name": "minScore", "type": "number", "step": 0.05, "optional": True, "additionalParams": True, "placeholder": "0.5", "description": "Between 0 and 1: the chunks that are less similar are ignored"}


def field(label, name, kind="string", **more):
    return {"label": label, "name": name, "type": kind, **more}


def extra(label, name, kind="string", **more):
    return field(label, name, kind, optional=True, additionalParams=True, **more)


def choice(label, name, default, *options, **more):
    return field(label, name, "options", default=default, options=[{"label": o, "name": n} for o, n in options], **more)


def database(name, label, description, credentials, *inputs, needed=False):
    """External vector database of vibeflow-vectorstores."""
    credential = {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": credentials}
    if not needed:
        credential["optional"] = True
    batch = extra("Upsert Batch Size", "batchSize", "number", step=1, placeholder="100", description="Number of chunks sent at once")
    return (name, label, "Vector Stores", description, [credential, *inputs, TOP_K, MIN_SCORE, batch])


DATABASES = [
    database("Astra", "Astra", "DataStax Astra DB. The address and the token are in the credential.", ["AstraDBApi"],
             field("Collection", "astraCollection", placeholder="my_documents", description="Created when it does not exist. Letters, digits and _ only."),
             choice("Similarity Metric", "similarityMetric", "cosine", ("cosine", "cosine"), ("euclidean", "euclidean"), ("dot_product", "dot_product"), optional=True, additionalParams=True, description="Used when the collection is created"),
             needed=True),
    database("couchbase", "Couchbase", "Couchbase Server 7.6.4 or later, or Capella, with the Data, Query and Search services", ["couchbaseApi"],
             field("Bucket Name", "bucketName", description="The bucket, the scope and the collection must exist"),
             field("Scope Name", "scopeName", placeholder="_default"),
             field("Collection Name", "collectionName", placeholder="_default"),
             field("Index Name", "indexName", placeholder="my-documents", description="Vector search index of the scope. Created when it does not exist."),
             extra("Content Field", "textKey", default="text"),
             extra("Embedded Field", "embeddingKey", default="embedding"),
             extra("Couchbase Metadata Filter", "couchbaseMetadataFilter", "json", placeholder='{"match": "guide.md", "field": "metadata.source"}', description="Search query: only the chunks that it finds. Its fields must be in the index."),
             extra("Certificate", "certificate", rows=4, placeholder="-----BEGIN CERTIFICATE-----", description="Root certificate of the cluster, in the PEM format, when it is not signed by a known authority"),
             needed=True),
    database("meilisearch", "Meilisearch", "Meilisearch 1.13 or later, or Meilisearch Cloud", ["meilisearchApi"],
             field("Host", "host", placeholder="http://localhost:7700"),
             field("Index Uid", "indexUid", placeholder="my-documents", description="Created when it does not exist"),
             extra("Semantic Ratio", "semanticRatio", "number", step=0.1, placeholder="1", description="1: search by the meaning only. Below: also by the words, 0 for the words only."),
             extra("Search Filter", "searchFilter", placeholder="metadata.source = 'guide.md'"),
             needed=True),
    database("mongoDBAtlas", "MongoDB Atlas", "MongoDB Atlas, or MongoDB 8.2 with its search service. The address is in the credential.", ["mongoDBUrlApi"],
             field("Database", "databaseName"),
             field("Collection Name", "collectionName", placeholder="my-documents", description="Created when it does not exist"),
             field("Index Name", "indexName", placeholder="my-index", description="Vector search index. Created when it does not exist."),
             extra("Content Field", "textKey", default="text"),
             extra("Embedded Field", "embeddingKey", default="embedding"),
             extra("Mongodb Metadata Filter", "mongoMetadataFilter", "json", placeholder='{"source": "guide.md"}', description="Its fields must be in the index with the type filter"),
             needed=True),
    database("redis", "Redis", "Redis 8, or Redis Stack, with its search commands. The address is in the credential.", ["redisCacheUrlApi", "redisCacheApi"],
             field("Index Name", "indexName", placeholder="my-documents", description="Created when it does not exist"),
             extra("Content Field", "contentKey", default="content"),
             extra("Metadata Field", "metadataKey", default="metadata"),
             extra("Vector Field", "vectorKey", default="content_vector"),
             needed=True),
    database("singlestore", "SingleStore", "SingleStore, by its Data API", ["singleStoreApi"],
             field("Host", "host", placeholder="svc-example.singlestore.com", description="A full address can be given: http://localhost:9000"),
             field("Database", "database"),
             extra("Table Name", "tableName", placeholder="embeddings", description="Created when it does not exist"),
             extra("Content Column Name", "contentColumnName", placeholder="content"),
             extra("Vector Column Name", "vectorColumnName", placeholder="vector"),
             extra("Metadata Column Name", "metadataColumnName", placeholder="metadata"),
             needed=True),
    database("supabase", "Supabase", "Supabase project with the pgvector extension. Create the table and its search function there first: the guide gives the SQL.", ["supabaseApi"],
             field("Supabase Project URL", "supabaseProjUrl", placeholder="https://example.supabase.co"),
             field("Table Name", "tableName", default="documents"),
             field("Query Name", "queryName", default="match_documents", description="Search function of the database"),
             extra("Supabase Metadata Filter", "supabaseMetadataFilter", "json", placeholder='{"source": "guide.md"}'),
             needed=True),
    database("upstash", "Upstash Vector", "Index hosted by Upstash. Create it there first, with the size of the vectors of the embedding model.", ["upstashVectorApi"],
             extra("Upstash Metadata Filter", "upstashMetadataFilter", placeholder="source = 'guide.md'"),
             needed=True),
    database("vectara", "Vectara", "Corpus hosted by Vectara, which makes its own vectors: those of the embedding model are not used. Create the corpus there first.", ["vectaraApi"],
             extra("Metadata Filter", "filter", placeholder="doc.source = 'guide.md'", description="The field must be a filter attribute of the corpus"),
             extra("Lambda", "lambda", "number", step=0.005, default=0, description="Part of the search by the words, from 0 to 1"),
             needed=True),
    database("chroma", "Chroma", "Chroma server, 1.0 or later, or Chroma Cloud", ["chromaApi"],
             field("Collection Name", "collectionName", placeholder="my-documents", description="Created when it does not exist"),
             field("Chroma URL", "chromaURL", optional=True, placeholder="http://localhost:8000"),
             extra("Chroma Metadata Filter", "chromaMetadataFilter", "json", placeholder='{"source": "guide.md"}')),
    database("elasticsearch", "Elasticsearch", "Elasticsearch 8 or later. The address is in the credential.", ["elasticsearchApi", "elasticSearchUserPassword"],
             field("Index Name", "indexName", placeholder="my-documents", description="Created when it does not exist"),
             choice("Similarity", "similarity", "cosine", ("cosine", "cosine"), ("l2_norm", "l2_norm"), ("dot_product", "dot_product"), optional=True, additionalParams=True),
             needed=True),
    database("milvus", "Milvus", "Milvus 2.4 or later, or Zilliz Cloud", ["milvusAuth"],
             field("Milvus Server URL", "milvusServerUrl", placeholder="http://localhost:19530"),
             field("Milvus Collection Name", "milvusCollection", placeholder="my_documents", description="Created when it does not exist"),
             extra("Milvus Partition Name", "milvusPartition", placeholder="_default"),
             extra("Milvus Text Field", "milvusTextField", placeholder="langchain_text"),
             extra("Milvus Filter", "milvusFilter", placeholder='source == "guide.md"')),
    database("openSearch", "OpenSearch", "OpenSearch 2 or later. The address is in the credential.", ["openSearchUrl"],
             field("Index Name", "indexName", placeholder="my-documents", description="Created when it does not exist"),
             choice("Engine", "engine", "lucene", ("lucene", "lucene"), ("faiss", "faiss"), ("nmslib", "nmslib"), optional=True, additionalParams=True, description="nmslib only exists before OpenSearch 3"),
             choice("Space Type", "spaceType", "cosinesimil", ("cosinesimil", "cosinesimil"), ("l2", "l2"), ("innerproduct", "innerproduct"), optional=True, additionalParams=True),
             needed=True),
    database("pinecone", "Pinecone", "Index hosted by Pinecone. Create it there first, with the size of the vectors of the embedding model.", ["pineconeApi"],
             field("Pinecone Index", "pineconeIndex"),
             field("Pinecone Namespace", "pineconeNamespace", optional=True, additionalParams=True, placeholder="my-first-namespace"),
             extra("Pinecone Text Key", "pineconeTextKey", placeholder="text"),
             extra("Pinecone Metadata Filter", "pineconeMetadataFilter", "json", placeholder='{"source": {"$eq": "guide.md"}}'),
             extra("Pinecone API URL", "pineconeUrl", placeholder="https://api.pinecone.io", description="Only for Pinecone Local"),
             needed=True),
    database("postgres", "Postgres", "PostgreSQL with the pgvector extension", ["PostgresApi"],
             field("Host", "host", placeholder="localhost"),
             field("Database", "database"),
             field("Port", "port", "number", step=1, optional=True, placeholder="5432"),
             field("SSL", "ssl", "boolean", optional=True, additionalParams=True, description="Refuses a server whose certificate is not valid"),
             extra("Table Name", "tableName", placeholder="documents", description="Created when it does not exist"),
             choice("Distance Strategy", "distanceStrategy", "cosine", ("Cosine", "cosine"), ("Euclidean", "euclidean"), ("Inner Product", "innerProduct"), optional=True, additionalParams=True),
             extra("Content Column Name", "contentColumnName", placeholder="pageContent"),
             extra("Postgres Metadata Filter", "pgMetadataFilter", "json", placeholder='{"source": "guide.md"}', description="Only the chunks that have these metadata"),
             needed=True),
    database("qdrant", "Qdrant", "Qdrant server, 1.10 or later, or Qdrant Cloud", ["qdrantApi"],
             field("Qdrant Server URL", "qdrantServerUrl", placeholder="http://localhost:6333"),
             field("Qdrant Collection Name", "qdrantCollection", placeholder="my-documents", description="Created when it does not exist"),
             choice("Similarity", "qdrantSimilarity", "Cosine", ("Cosine", "Cosine"), ("Euclid", "Euclid"), ("Dot", "Dot"), optional=True, additionalParams=True),
             extra("Content Key", "contentPayloadKey", placeholder="content"),
             extra("Metadata Key", "metadataPayloadKey", placeholder="metadata"),
             extra("Additional Collection Configuration", "qdrantCollectionConfiguration", "json", description="Used when the collection is created"),
             extra("Qdrant Search Filter", "qdrantFilter", "json", placeholder='{"must": [{"key": "metadata.source", "match": {"value": "guide.md"}}]}')),
    database("weaviate", "Weaviate", "Weaviate server or Weaviate Cloud", ["weaviateApi"],
             field("Weaviate Host/URL", "weaviateHost", placeholder="localhost:8080"),
             field("HTTP Secure", "weaviateHttpSecure", "boolean", default=True, optional=True, description="Switch it off for a local server"),
             field("Weaviate Index", "weaviateIndex", placeholder="Documents", description="Starts with a capital letter. Created when it does not exist."),
             extra("Weaviate Text Key", "weaviateTextKey", placeholder="text"),
             extra("Weaviate Search Filter", "weaviateFilter", "json", placeholder='{"path": ["source"], "operator": "Equal", "valueText": "guide.md"}')),
]

OFFICE = "application/vnd.openxmlformats-officedocument."
DRIVE_TYPES = [
    ("Google Docs", "application/vnd.google-apps.document"), ("Google Sheets", "application/vnd.google-apps.spreadsheet"),
    ("Google Slides", "application/vnd.google-apps.presentation"), ("PDF Files", "application/pdf"), ("Text Files", "text/plain"),
    ("Word Documents", OFFICE + "wordprocessingml.document"), ("PowerPoint", OFFICE + "presentationml.presentation"),
    ("Excel Files", OFFICE + "spreadsheetml.sheet")]
UNSTRUCTURED_TYPES = "doc docx eml epub heic htm html jpeg jpg md msg odt pdf png ppt pptx rtf text txt xls xlsx".split()
LANGUAGES = [("English", "eng"), ("Spanish", "spa"), ("Mandarin Chinese", "cmn"), ("Hindi", "hin"), ("Arabic", "ara"), ("Portuguese", "por"), ("Bengali", "ben"),
             ("Russian", "rus"), ("Japanese", "jpn"), ("Punjabi", "pan"), ("German", "deu"), ("Korean", "kor"), ("French", "fra"), ("Italian", "ita"), ("Vietnamese", "vie")]
AGENTS = [("Desktop", "desktop"), ("Desktop Chrome", "desktop_chrome"), ("Desktop Edge", "desktop_edge"), ("Desktop Firefox", "desktop_firefox"),
          ("Desktop Opera", "desktop_opera"), ("Desktop Safari", "desktop_safari"), ("Mobile", "mobile"), ("Mobile Android", "mobile_android"),
          ("Mobile iOS", "mobile_ios"), ("Tablet", "tablet"), ("Tablet Android", "tablet_android"), ("Tablet iOS", "tablet_ios")]


def pairs(l):
    return [{"label": a, "name": b} for a, b in l]


def when(*modes):
    return {"show": {"crawlerType": list(modes)}}


S3_INPUTS = [
    field("Bucket", "bucketName"),
    field("Region", "region", "options", freeSolo=True, default="us-east-1", options=[{"label": r, "name": r} for r in AWS_REGIONS]),
    extra("Server URL", "serverUrl", placeholder="http://localhost:9000", description="Address of a service compatible with S3. Default: AWS")]
SERVICE_LOADERS = [
    loader("microsoftWord", "Microsoft Word", "Load data from Microsoft Word files", file_input("Word File", "docxFile", ".docx")),
    loader("epubFile", "Epub File", "Load data from EPUB files", file_input("Epub File", "epubFile", ".epub"),
           choice("Usage", "usage", "perChapter", ("One document per chapter", "perChapter"), ("One document per file", "perFile"))),
    loader("notionFolder", "Notion Folder", "Load the pages of a Notion workspace exported in Markdown, once the archive is extracted",
           field("Notion Folder", "notionFolder", placeholder="C:/export-notion", description="Folder of the computer that runs VibeFlow")),
    service("notionPage", "Notion Page", "Load a Notion page and its child pages, each in its own document", ["notionApi"],
            field("Notion Page Id", "pageId", placeholder="b34ca03f219c4420a6046fc4bdfdf7b4", description="Address of the page, or the 32 characters at its end. The page must be shared with the integration.")),
    service("notionDB", "Notion Database", "Load a Notion database: one document per row, with its properties as metadata", ["notionApi"],
            field("Notion Database Id", "databaseId", placeholder="b34ca03f219c4420a6046fc4bdfdf7b4", description="Address of the database, or its 32 characters. The database must be shared with the integration.")),
    service("airtable", "Airtable", "Load data from an Airtable table: one document per record", ["airtableApi"],
            field("Base Id", "baseId", placeholder="app11RobdGoX0YNsC", description="Part of the address of the table that starts with app"),
            field("Table Id", "tableId", placeholder="tblJdmvbrgizbYICO", description="Part of the address of the table that starts with tbl"),
            field("View Id", "viewId", optional=True, placeholder="viw9UrP77Id0CE4ee", description="Part of the address that starts with viw"),
            extra("Include Only Fields", "fields", placeholder="Name, Assignee", description="Names or IDs of the fields, separated by commas. Empty: all of them"),
            extra("Return All", "returnAll", "boolean", default=True, description="Every record, instead of a limited number"),
            extra("Limit", "limit", "number", step=1, default=100, description="Number of records, without Return All", hide={"returnAll": True}),
            extra("Filter By Formula", "filterByFormula", placeholder='NOT({Id} = "")', description="Airtable formula: only the records for which it is true are kept")),
    service("confluence", "Confluence", "Load the pages of a Confluence space", ["confluenceCloudApi", "confluenceServerDCApi"],
            field("Base URL", "baseUrl", placeholder="https://example.atlassian.net/wiki"),
            field("Space Key", "spaceKey", placeholder="DOC", description="Key of the space, shown in the address of its pages after /spaces/"),
            field("Limit", "limit", "number", step=1, default=0, optional=True, description="Number of pages, 0 for all of them")),
    service("jira", "Jira", "Load the issues of a Jira project", ["jiraApi", "jiraApiBearerToken"],
            field("Host", "host", placeholder="https://example.atlassian.net"),
            field("Project Key", "projectKey", placeholder="PROJ"),
            field("Limit per request", "limitPerRequest", "number", step=1, optional=True, placeholder="100", description="100 at most. All the issues are read in any case."),
            field("Created after", "createdAfter", optional=True, placeholder="2026-01-31")),
    service("github", "Github", "Load the text files of a GitHub repository", ["githubApi"],
            field("Repo Link", "repoLink", placeholder="https://github.com/owner/repository", description="A link to a folder (/tree/branch/folder) reads this folder only"),
            field("Branch", "branch", default="main"),
            field("Recursive", "recursive", "boolean", optional=True, description="Also reads the subfolders"),
            extra("Max Concurrency", "maxConcurrency", "number", step=1, placeholder="4", description="Files read at the same time, 16 at most"),
            extra("Github Base URL", "githubBaseUrl", placeholder="https://git.example.com", description="Address of a GitHub Enterprise server"),
            extra("Github Instance API", "githubInstanceApi", placeholder="https://git.example.com/api/v3", description="Address of the API of this server"),
            extra("Ignore Paths", "ignorePath", rows=4, placeholder='["*.md", "docs/"]', description="Paths not to read, written as in a .gitignore file"),
            extra("Max Retries", "maxRetries", "number", step=1, placeholder="2", description="New tries of a request when the service is busy"),
            needed=False),
    service("figma", "Figma", "Load the names and the texts of a Figma file", ["figmaApi"],
            field("File Key", "fileKey", placeholder="key", description="Part of the address after /file/ or /design/"),
            field("Node IDs", "nodeIds", placeholder="0:1, 1:2", description="IDs separated by commas. The address of a selected element gives its ID after node-id="),
            field("Recursive", "recursive", "boolean", optional=True, description="Every level, instead of the first one only")),
    service("googleDrive", "Google Drive", "Load files from Google Drive", ["googleDriveOAuth2"],
            field("Select Files", "selectedFiles", "asyncMultiOptions", loadMethod="listFiles", optional=True, description="Files to read. None: those of the folder below"),
            field("Folder ID", "folderId", optional=True, placeholder="1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms", description="End of the address of the folder"),
            field("File Types", "fileTypes", "multiOptions", optional=True, options=pairs(DRIVE_TYPES), default=[t for _, t in DRIVE_TYPES], description="Types of files read in a folder"),
            field("Include Subfolders", "includeSubfolders", "boolean", default=False, optional=True),
            field("Include Shared Drives", "includeSharedDrives", "boolean", default=False, optional=True),
            field("Max Files", "maxFiles", "number", step=1, default=50, optional=True)),
    service("googleSheets", "Google Sheets", "Load data from Google Sheets: one document per row", ["googleSheetsOAuth2"],
            field("Select Spreadsheet", "spreadsheetIds", "asyncMultiOptions", loadMethod="listSpreadsheets"),
            field("Sheet Names", "sheetNames", optional=True, placeholder="Sheet1, Sheet2", description="Separated by commas. Empty: all the sheets"),
            field("Range", "range", optional=True, placeholder="A1:E10", description="Empty: the whole sheet"),
            field("Include Headers", "includeHeaders", "boolean", default=True, description="The first row holds the names of the columns"),
            choice("Value Render Option", "valueRenderOption", "FORMATTED_VALUE", ("Formatted Value", "FORMATTED_VALUE"), ("Unformatted Value", "UNFORMATTED_VALUE"), ("Formula", "FORMULA"), optional=True)),
    service("S3", "S3", "Load a file of an Amazon S3 bucket", ["awsApi"], *S3_INPUTS,
            field("Object Key", "keyName", placeholder="reports/2026.pdf", description="Full name of the file in the bucket"),
            extra("Pdf Usage", "pdfUsage", "options", options=PDF_USAGE, default="perPage")),
    service("s3Directory", "S3 Directory", "Load the files of an Amazon S3 bucket. The unknown types of files are ignored.", ["awsApi"], *S3_INPUTS,
            field("Prefix", "prefix", optional=True, placeholder="reports/2026/", description="Only the files whose name starts with this text"),
            extra("Pdf Usage", "pdfUsage", "options", options=PDF_USAGE, default="perPage")),
    loader("apiLoader", "API Loader", "Load the answer of a web API",
           choice("Method", "method", "GET", ("GET", "GET"), ("POST", "POST")),
           field("URL", "url", placeholder="https://api.example.com/articles"),
           extra("Headers", "headers", "json", placeholder='{"Accept": "application/json"}'),
           extra("Body", "body", "json", show={"method": ["POST"]}),
           extra("SSL Certificate", "caFile", rows=4, placeholder="-----BEGIN CERTIFICATE-----", description="Certificate of a private authority, in PEM format")),
    loader("customDocumentLoader", "Custom Document Loader", "Load documents with a JavaScript function",
           field("Input Variables", "functionInputVariables", "json", optional=True, placeholder='{"city": "Paris"}', description="Values used in the function with the prefix $: $city"),
           field("Javascript Function", "javascriptFunction", "code", description="Returns a text, or an array of { pageContent, metadata }. fetch and $vars can be used.",
                 codeExample="const r = await fetch('https://api.example.com/articles');\nconst articles = await r.json();\nreturn articles.map((a) => ({ pageContent: a.text, metadata: { title: a.title } }));")),
    service("fireCrawl", "FireCrawl", "Load web pages with FireCrawl, those built by JavaScript included", ["fireCrawlApi"],
            field("Type", "crawlerType", "options", default="crawl", options=[
                {"label": "Crawl", "name": "crawl", "description": "A page and the pages it leads to"}, {"label": "Scrape", "name": "scrape", "description": "The given pages only"},
                {"label": "Extract", "name": "extract", "description": "Data described by a schema or a prompt"}, {"label": "Search", "name": "search", "description": "Results of a web search"}]),
            field("URLs", "url", placeholder="https://docs.example.com", description="Several addresses can be separated by commas, except for a crawl", **when("crawl", "scrape", "extract")),
            extra("Include Tags", "includeTags", description="HTML tags to keep, separated by commas", **when("scrape")),
            extra("Exclude Tags", "excludeTags", description="HTML tags to remove, separated by commas", **when("scrape")),
            extra("Only Main Content", "onlyMainContent", "boolean", default=True, description="Without the menus, the header and the footer", **when("scrape")),
            extra("Limit", "limit", "number", step=1, default=100, description="Number of pages. Each page is billed by the service.", **when("crawl")),
            extra("Include Paths", "includePaths", placeholder="blog/.*, news/.*", description="Regular expressions of the paths to read, separated by commas", **when("crawl")),
            extra("Exclude Paths", "excludePaths", placeholder="blog/.*, news/.*", description="Regular expressions of the paths not to read, separated by commas", **when("crawl")),
            field("Schema", "extractSchema", "json", optional=True, description="JSON schema of the data", **when("extract")),
            field("Prompt", "extractPrompt", rows=4, optional=True, description="What to extract, in plain words", **when("extract")),
            field("Query", "searchQuery", **when("search")),
            extra("Limit", "searchLimit", "number", step=1, default=5, description="Number of results, 100 at most", **when("search")),
            extra("Country", "searchCountry", placeholder="us", description="Code of the country of the search", **when("search")),
            extra("Timeout", "searchTimeout", "number", step=1, default=60000, description="In milliseconds", **when("search"))),
    service("spiderDocumentLoaders", "Spider Document Loaders", "Load web pages with Spider", ["spiderApi"],
            field("Mode", "mode", "options", default="scrape", options=[
                {"label": "Scrape", "name": "scrape", "description": "One page"}, {"label": "Crawl", "name": "crawl", "description": "The pages of a site"}]),
            field("Web Page URL", "url", placeholder="https://example.com"),
            field("Limit", "limit", "number", step=1, default=25, description="Number of pages", show={"mode": ["crawl"]}),
            extra("Additional Parameters", "params", "json", placeholder='{ "anti_bot": true }', description="Other options of the service")),
    service("apifyWebsiteContentCrawler", "Apify Website Content Crawler", "Load the pages of a site with Apify", ["apifyApi"],
            field("Start URLs", "urls", placeholder="https://docs.example.com", description="Separated by commas"),
            choice("Crawler type", "crawlerType", "playwright:firefox", ("Headless web browser (Chrome+Playwright)", "playwright:chrome"), ("Stealthy web browser (Firefox+Playwright)", "playwright:firefox"),
                   ("Raw HTTP client (Cheerio)", "cheerio"), ("Raw HTTP client with JavaScript execution (JSDOM) [experimental]", "jsdom")),
            extra("Max crawling depth", "maxCrawlDepth", "number", step=1, default=1),
            extra("Max crawl pages", "maxCrawlPages", "number", step=1, default=3),
            extra("Additional input", "additionalInput", "json", description="Other options of the crawler")),
    service("oxylabs", "Oxylabs", "Load web pages and results of shops with Oxylabs", ["oxylabsApi"],
            field("Query", "query", description="Address of the page for Universal, words or number of the product for the others"),
            choice("Source", "source", "universal", ("Universal", "universal"), ("Google Search", "google_search"), ("Amazon Product", "amazon_product"), ("Amazon Search", "amazon_search")),
            field("Geolocation", "geo_location", optional=True, placeholder="France"),
            field("Render", "render", "boolean", optional=True, default=False, description="Runs the JavaScript of the page"),
            field("Parse", "parse", "boolean", optional=True, default=False, description="Structured data, for the pages that the service knows"),
            field("User Agent Type", "user_agent_type", "options", optional=True, options=pairs(AGENTS))),
    loader("gitbook", "GitBook", "Load the pages of a GitBook site",
           field("Web Path", "webPath", placeholder="https://docs.example.com/", description="Address of a page, or of the site to load all its pages"),
           field("Should Load All Paths", "shouldLoadAllPaths", "boolean", optional=True, description="Reads every page of the site map, 1000 at most")),
    service("braveSearchApiLoader", "BraveSearch API Document Loader", "Load the results of a Brave search", ["braveSearchApi"], field("Query", "query")),
    service("searchApi", "SearchApi For Web Search", "Load the results of a search made by SearchApi", ["searchApi"],
            field("Query", "query", optional=True),
            extra("Custom Parameters", "customParameters", "json", placeholder='{"engine": "google_news"}', description="Other parameters of the service")),
    service("serpApi", "SerpApi For Web Search", "Load the results of a Google search made by SerpApi", ["serpApi"], field("Query", "query")),
    service("unstructuredFileLoader", "Unstructured File Loader", "Read files with Unstructured, scanned documents and e-mails included", ["unstructuredApi"],
            file_input("Files Upload", "fileObject", ".txt,.text,.pdf,.docx,.doc,.jpg,.jpeg,.png,.eml,.html,.htm,.md,.pptx,.ppt,.msg,.rtf,.xlsx,.xls,.odt,.epub"),
            field("Unstructured API URL", "unstructuredAPIUrl", placeholder="http://localhost:8000/general/v0/general", description="Address of the service, or of your own server"),
            extra("Strategy", "strategy", "options", default="auto", options=pairs([("Hi-Res", "hi_res"), ("Fast", "fast"), ("OCR Only", "ocr_only"), ("Auto", "auto")]), description="How the PDF files and the pictures are read"),
            extra("Encoding", "encoding", default="utf-8"),
            extra("Skip Infer Table Types", "skipInferTableTypes", "multiOptions", options=[{"label": t, "name": t} for t in UNSTRUCTURED_TYPES], default=["pdf", "jpg", "png"], description="Types of files whose tables are not looked for"),
            extra("Hi-Res Model Name", "hiResModelName", "options", options=[{"label": m, "name": m} for m in ("chipper", "detectron2_onnx", "yolox", "yolox_quantized")]),
            extra("Chunking Strategy", "chunkingStrategy", "options", default="by_title", options=pairs([("None", "None"), ("Basic", "basic"), ("By Title", "by_title"), ("By Page", "by_page"), ("By Similarity", "by_similarity")])),
            extra("OCR Languages", "ocrLanguages", "multiOptions", options=pairs(LANGUAGES)),
            extra("Source ID Key", "sourceIdKey", default="source", description="Metadata key that receives the name of the file"),
            extra("Coordinates", "coordinates", "boolean", default=False, description="Gives the place of each element in the page"),
            extra("XML Keep Tags", "xmlKeepTags", "boolean"),
            extra("Include Page Breaks", "includePageBreaks", "boolean"),
            extra("Multi-Page Sections", "multiPageSections", "boolean"),
            extra("Combine Under N Chars", "combineUnderNChars", "number", step=1),
            extra("New After N Chars", "newAfterNChars", "number", step=1),
            extra("Max Characters", "maxCharacters", "number", step=1, placeholder="500"),
            needed=False),
]

DOCUMENTS = [
    loader("fileLoader", "File Loader", "Text, Markdown, HTML, PDF, Word, Excel, PowerPoint, EPUB, CSV, JSON and source code files",
           file_input("File", "file", DOC_TYPES),
           {"label": "Pdf Usage", "name": "usage", "type": "options", "options": PDF_USAGE, "default": "perPage", "optional": True, "additionalParams": True},
           {**POINTER, "additionalParams": True}),
    loader("pdfFile", "Pdf File", "Load data from PDF files", file_input("Pdf File", "pdfFile", ".pdf"),
           {"label": "Usage", "name": "usage", "type": "options", "options": PDF_USAGE, "default": "perPage"}),
    loader("docxFile", "Docx File", "Load data from DOCX files", file_input("Docx File", "docxFile", ".docx")),
    loader("microsoftExcel", "Microsoft Excel", "Load data from Microsoft Excel files: one document per row", file_input("Excel File", "excelFile", ".xlsx,.xlsm")),
    loader("microsoftPowerpoint", "Microsoft PowerPoint", "Load data from Microsoft PowerPoint files: one document per slide", file_input("PowerPoint File", "powerpointFile", ".pptx")),
    loader("textFile", "Text File", "Load data from text files", file_input("Txt File", "txtFile", ".txt,.md,.html,.htm,.log,.xml,.yaml,.yml,.sql,.py,.js,.ts,.rs,.java,.go,.c,.cpp,.cs,.php,.rb")),
    loader("csvFile", "Csv File", "Load data from CSV files: one document per line", file_input("Csv File", "csvFile", ".csv"),
           {"label": "Single Column Extraction", "name": "columnName", "type": "string", "optional": True, "description": "Keep only this column", "placeholder": "Enter column name"}),
    loader("jsonFile", "Json File", "Load data from JSON files", file_input("Json File", "jsonFile", ".json"),
           {"label": "Separate by JSON Object (JSON Array)", "name": "separateByObject", "type": "boolean", "default": False, "optional": True, "description": "One document per object of the array"},
           {"label": "Pointers Extraction (separated by commas)", "name": "pointersName", "type": "string", "optional": True, "placeholder": "key1, key2", "hide": {"separateByObject": True}, "description": "Keys whose texts are kept. Empty: every text of the file."}),
    loader("jsonlinesFile", "Json Lines File", "Load data from JSON Lines files: one document per line", file_input("Jsonlines File", "jsonlinesFile", ".jsonl,.ndjson"), POINTER),
    loader("plainText", "Plain Text", "Load data from plain text", {"label": "Text", "name": "text", "type": "string", "rows": 8, "placeholder": "Text to index"}),
    loader("folderFiles", "Folder with Files", "Load data from a folder of the computer that runs VibeFlow",
           {"label": "Folder Path", "name": "folderPath", "type": "string", "placeholder": "C:/documents"},
           {"label": "Recursive", "name": "recursive", "type": "boolean", "optional": True},
           {"label": "Pdf Usage", "name": "pdfUsage", "type": "options", "options": PDF_USAGE, "default": "perPage", "optional": True, "additionalParams": True},
           {**POINTER, "additionalParams": True}),
    *(loader(name, label, "Load data from web pages opened in a browser, which runs their scripts. Needs Chrome, Chromium or Edge on the server.",
             field("URL", "url", placeholder="https://example.com"),
             {**RELATIVE_LINKS, "additionalParams": True}, {**LINKS_LIMIT, "additionalParams": True},
             extra("Wait Until", "waitUntilGoToOption", "options", options=[{"label": o, "name": n, "description": d} for o, n, d in waits], description="Moment when a page is considered as loaded. Default: Load."),
             extra("Wait for selector to load", "waitForSelector", placeholder="#content", description="Waits for an element chosen by this CSS selector, 30 seconds at most"),
             extra("CSS Selector", "cssSelector", placeholder="main article", description="Keeps only the elements chosen by this CSS selector"))
      for name, label, waits in [
          ("playwrightWebScraper", "Playwright Web Scraper", [*WAITS, ("Network Idle", "networkidle", "No request for half a second"), ("Commit", "commit", "The site has answered")]),
          ("puppeteerWebScraper", "Puppeteer Web Scraper", [*WAITS, ("Network Idle 0", "networkidle0", "No request for half a second"), ("Network Idle 2", "networkidle2", "Two requests at most for half a second")])]),
    loader("cheerioWebScraper", "Web Pages", "Load data from web pages. For the pages built by JavaScript, use Playwright Web Scraper.",
           {"label": "URL", "name": "url", "type": "string", "placeholder": "https://example.com"},
           RELATIVE_LINKS, LINKS_LIMIT,
           {"label": "Selector (CSS)", "name": "selector", "type": "string", "optional": True, "additionalParams": True, "description": "Keeps only the elements chosen by this CSS selector", "placeholder": "main article"}),
    *SERVICE_LOADERS,
    ("recursiveCharacterTextSplitter", "Recursive Character Text Splitter", "Text Splitters", "Cuts at the paragraphs, then at the lines, then at the words", [
        *CHUNK, {"label": "Custom Separators", "name": "separators", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "placeholder": '["|", "##", ">", "-"]', "description": "JSON list of separators, tried in order"}]),
    ("characterTextSplitter", "Character Text Splitter", "Text Splitters", "Cuts at one separator only", [
        *CHUNK, {"label": "Custom Separator", "name": "separator", "type": "string", "optional": True, "placeholder": "\\n\\n", "description": "Default: an empty line"}]),
    ("markdownTextSplitter", "Markdown Text Splitter", "Text Splitters", "Cuts at the Markdown headings", [
        *CHUNK, {"label": "Split by Headers", "name": "splitByHeaders", "type": "options", "default": "disabled", "optional": True, "description": "Starts a new chunk at each heading",
                 "options": [{"label": "Disabled", "name": "disabled"}, *({"label": f"Headings 1 to {i}" if i > 1 else "Headings 1", "name": f"h{i}"} for i in range(1, 7))]}]),
    ("htmlToMarkdownTextSplitter", "HtmlToMarkdown Text Splitter", "Text Splitters", "Converts HTML to Markdown, then cuts at the headings", CHUNK),
    ("codeTextSplitter", "Code Text Splitter", "Text Splitters", "Cuts source code before its classes, its functions, then its instructions", [
        field("Language", "language", "options", options=[{"label": c, "name": c} for c in CODE]), *CHUNK]),
    ("tokenTextSplitter", "Token Text Splitter", "Text Splitters", "Cuts at a number of tokens, counted as the models of OpenAI do", [
        choice("Encoding Name", "encodingName", "gpt2", *((e, e) for e in ENCODINGS)),
        {**CHUNK[0], "description": "Number of tokens in each chunk"}, {**CHUNK[1], "description": "Number of tokens shared by two neighbouring chunks"}]),
    ("vibeflowVectorStore", "Local Vector Store", "Vector Stores", "Vectors kept in the database of VibeFlow, with an exact search", [
        TOP_K, MIN_SCORE]),
    *DATABASES,
]

# Credentials whose fields are missing, incomplete or no longer accepted in the annex.
def google(scope, note=""):
    return {
        "description": "OAuth client of the Google Cloud console, of the type Web application. Save, then Authenticate." + note,
        "inputs": [
            {"label": "Authorization URL", "name": "authorizationUrl", "type": "string", "default": "https://accounts.google.com/o/oauth2/v2/auth"},
            {"label": "Access Token URL", "name": "accessTokenUrl", "type": "string", "default": "https://oauth2.googleapis.com/token"},
            {"label": "Client ID", "name": "clientId", "type": "string"},
            {"label": "Client Secret", "name": "clientSecret", "type": "password"},
            {"label": "Additional Parameters", "name": "additionalParameters", "type": "string", "optional": True, "default": "access_type=offline&prompt=consent"},
            {"label": "Scope", "name": "scope", "type": "string", "default": scope}]}


GOOGLE_SCOPE = "https://www.googleapis.com/auth/"
GOOGLE_TEST = " While the Google application is in test, Google ends the connection after 7 days."


def microsoft(tenant, scope, note):
    base = f"https://login.microsoftonline.com/{tenant}/oauth2/v2.0/"
    return {
        "description": "Application registered in Microsoft Entra, with a redirect address of the type Web. Microsoft accepts http for localhost only: "
                       "on your own computer, open VibeFlow at http://localhost and not at http://127.0.0.1. Save, then Authenticate. " + note,
        "inputs": [
            {"label": "Authorization URL", "name": "authorizationUrl", "type": "string", "default": base + "authorize"},
            {"label": "Access Token URL", "name": "accessTokenUrl", "type": "string", "default": base + "token"},
            {"label": "Client ID", "name": "clientId", "type": "string"},
            {"label": "Client Secret", "name": "clientSecret", "type": "password"},
            {"label": "Scope", "name": "scope", "type": "string", "default": scope}]}


CREDENTIALS = {
    "githubApi": {"description": "Personal access token of GitHub. Give it only the repositories and the rights that the agent needs."},
    "PostgresUrl": {
        "description": "Prefer a database account that can only read.",
        "inputs": [{"label": "Postgres URL", "name": "postgresUrl", "type": "url", "placeholder": "postgresql://user:password@localhost:5432/mydatabase"}]},
    "pipedreamOAuthApi": {
        "description": "OAuth client of a Pipedream Connect project.",
        "inputs": [
            {"label": "Client ID", "name": "clientId", "type": "string"},
            {"label": "Client Secret", "name": "clientSecret", "type": "password"},
            {"label": "Project ID", "name": "projectId", "type": "string", "placeholder": "proj_..."},
            {"label": "OAuth Scopes", "name": "oauthScopes", "type": "string", "optional": True, "placeholder": "connect:*",
             "description": "Separated by spaces. Empty: every scope of the client."}]},
    "microsoftOutlookOAuth2": microsoft(
        "common", "openid offline_access Calendars.ReadWrite Mail.ReadWrite Mail.Send",
        "If the application is reserved to one organization, replace common by its tenant ID in both addresses."),
    "microsoftTeamsOAuth2": microsoft(
        "organizations",
        "openid offline_access User.Read Chat.ReadWrite ChannelMessage.Send Channel.ReadBasic.All Channel.Create Channel.Delete.All "
        "ChannelSettings.ReadWrite.All ChannelMember.ReadWrite.All ChannelMessage.Read.All ChannelMessage.ReadWrite ChatMember.ReadWrite",
        "Work or school accounts only. If the application is reserved to one organization, replace organizations by its tenant ID in both addresses. "
        "An administrator must approve the scopes after Channel.ReadBasic.All: without one, keep only the scopes before them, which are enough for the chats and to write in a channel."),
    "jiraApi": {"description": "Jira Cloud: the email address of the account and an API token, created at id.atlassian.com."},
    "jiraApiBearerToken": {"description": "Jira Server or Data Center: a personal access token, created in the profile of the user."},
    "stripeApi": {"description": "Prefer a restricted key (rk_...) that has only the rights the agent needs. A test key (sk_test_..., rk_test_...) touches no real payment."},
    "googleCalendarOAuth2": google(GOOGLE_SCOPE + "calendar", " Enable the Google Calendar API in the project." + GOOGLE_TEST),
    "googleDocsOAuth2": google(GOOGLE_SCOPE + "documents", " Enable the Google Docs API in the project." + GOOGLE_TEST),
    "googleDriveOAuth2": google(GOOGLE_SCOPE + "drive", " Enable the Google Drive API in the project. To read files only, as the document loader does, "
                                "the scope https://www.googleapis.com/auth/drive.readonly is enough." + GOOGLE_TEST),
    "googleSheetsOAuth2": google(f"{GOOGLE_SCOPE}spreadsheets {GOOGLE_SCOPE}drive.metadata.readonly", " Enable the Google Sheets and Google Drive APIs in the project. "
                                 "To read only, as the document loader does, replace spreadsheets by spreadsheets.readonly." + GOOGLE_TEST),
    "gmailOAuth2": google(" ".join(GOOGLE_SCOPE + s for s in ("gmail.readonly", "gmail.compose", "gmail.modify", "gmail.labels")),
                          " To delete messages for good, add the scope https://mail.google.com/."),
    "slackApi": {
        "description": "Bot User OAuth Token of a Slack app installed in the workspace. Scopes used by the tools: channels:history, channels:read, chat:write, reactions:write, users:read, users.profile:read.",
        "inputs": [
            {"label": "Bot Token", "name": "botToken", "type": "password", "placeholder": "xoxb-..."},
            {"label": "Team ID", "name": "teamId", "type": "string", "optional": True, "placeholder": "T0123456789"}]},
    "slackOAuth2": {
        "description": "Account of a person, for the MCP server of Slack. The Slack app must allow this server, and Slack only sends the browser back to an https address. Save, then Authenticate.",
        "inputs": [
            {"label": "Authorization URL", "name": "authorizationUrl", "type": "string", "default": "https://slack.com/oauth/v2_user/authorize"},
            {"label": "Access Token URL", "name": "accessTokenUrl", "type": "string", "default": "https://slack.com/api/oauth.v2.user.access"},
            {"label": "Client ID", "name": "clientId", "type": "string"},
            {"label": "Client Secret", "name": "clientSecret", "type": "password"},
            {"label": "Additional Parameters", "name": "additionalParameters", "type": "string", "optional": True},
            {"label": "Scope", "name": "scope", "type": "string", "default": ",".join((
                "search:read.public", "search:read.private", "search:read.mpim", "search:read.im", "search:read.files", "search:read.users",
                "groups:history", "mpim:history", "im:history", "channels:history", "chat:write", "canvases:read", "canvases:write",
                "users:read", "users:read.email"))}]},
    "fireCrawlApi": {"inputs": [
        {"label": "FireCrawl API", "name": "firecrawlApiToken", "type": "password"},
        {"label": "FireCrawl API URL", "name": "firecrawlApiUrl", "type": "string", "optional": True, "placeholder": "https://api.firecrawl.dev"}]},
    "googleVertexAuth": {
        "description": "Account that may use Vertex AI. Give the JSON file of a service account, or its path on the computer that runs VibeFlow.",
        "inputs": [
            {"label": "Google Credential JSON Object", "name": "googleApplicationCredential", "type": "password", "optional": True, "placeholder": "Content of the JSON file"},
            {"label": "Google Application Credential File Path", "name": "googleApplicationCredentialFilePath", "type": "string", "optional": True, "placeholder": "C:/keys/service-account.json"},
            {"label": "Project ID", "name": "projectID", "type": "string", "optional": True, "placeholder": "Default: the project of the file"}]},
    "ibmWatsonx": {"inputs": [
        {"label": "Version", "name": "version", "type": "string", "placeholder": "YYYY-MM-DD"},
        {"label": "Service URL", "name": "serviceUrl", "type": "string", "placeholder": "https://us-south.ml.cloud.ibm.com"},
        {"label": "Project ID", "name": "projectId", "type": "string"},
        {"label": "Watsonx AI Auth Type", "name": "watsonxAIAuthType", "type": "options", "default": "iam",
         "options": [{"label": "IAM", "name": "iam"}, {"label": "Bearer Token", "name": "bearertoken"}]},
        {"label": "Watsonx AI IAM API Key", "name": "watsonxAIApikey", "type": "password", "optional": True},
        {"label": "Watsonx AI Bearer Token", "name": "watsonxAIBearerToken", "type": "password", "optional": True}]},
    "awsApi": {
        "description": "Access keys of an IAM user. With a role, they are only used to obtain its temporary keys.",
        "inputs": [
            {"label": "AWS Access Key", "name": "awsKey", "type": "password"},
            {"label": "AWS Secret Access Key", "name": "awsSecret", "type": "password"},
            {"label": "AWS Session Key", "name": "awsSession", "type": "password", "optional": True},
            {"label": "Role ARN", "name": "roleArn", "type": "string", "optional": True, "placeholder": "arn:aws:iam::123456789012:role/vibeflow"},
            {"label": "External ID", "name": "externalId", "type": "string", "optional": True}]},
    "voyageAIApi": {"inputs": [
        {"label": "Voyage AI Endpoint", "name": "endpoint", "type": "string", "optional": True, "placeholder": "https://api.voyageai.com/v1/embeddings"},
        {"label": "Voyage AI API Key", "name": "apiKey", "type": "password"}]},
    "baiduQianfanApi": {
        "description": "API key of the Qianfan console (version 2 of the service). It starts with bce-v3/.",
        "inputs": [{"label": "Qianfan API Key", "name": "qianfanApiKey", "type": "password"}]},
}

# Analytics services without a credential in the annex (« Analytics » of an agentflow).
EXTRA_CREDENTIALS = [
    {"label": "Lunary API", "name": "lunaryApi", "version": 1.0, "inputs": [
        ["App ID", "lunaryAppId", "password"], ["Endpoint", "lunaryEndpoint", "string"]]},
    {"label": "Phoenix API", "name": "phoenixApi", "version": 1.0, "inputs": [
        ["API Key", "phoenixApiKey", "password"], ["Endpoint", "phoenixEndpoint", "string"]]},
]

ROOT_INPUT = {"label": "Workspace Root", "name": "workspaceRoot", "type": "string", "optional": True,
              "description": "Directory used when the conversation has no project workspace. Default: the VibeFlow data directory."}
NATIVE_TOOLS = [
    ("readTool", "Read", "Read files, folders and glob patterns", [ROOT_INPUT]),
    ("writeTool", "Write", "Create files and folders inside the workspace", [ROOT_INPUT]),
    ("editTool", "Edit", "Modify or rename files inside the workspace and return a diff", [ROOT_INPUT]),
    ("deleteTool", "Delete", "Permanently delete files or folders inside the workspace", [ROOT_INPUT]),
    ("lsTool", "Ls", "List folders", [ROOT_INPUT]),
    ("grepTool", "Grep", "Search text with regular expressions", [ROOT_INPUT]),
    ("bashTool", "Bash", "Run any shell command on the host", [ROOT_INPUT]),
    ("gitTool", "Git", "Run allow-listed git commands (no push, pull, merge or config)", [ROOT_INPUT]),
    ("calculator", "Calculator", "Perform calculations on response", []),
    ("currentDateTime", "CurrentDateTime", "Get todays day, date and time.", [
        {"label": "Timezone", "name": "timezone", "type": "string", "optional": True, "placeholder": "Europe/Paris"}]),
]



def cred(*names):
    return {"label": "Connect Credential", "name": "credential", "type": "credential", "credentialNames": list(names)}


def opts(*names):
    return [{"label": n, "name": n} for n in names]


def opt_pairs(*pairs):
    return [{"label": l, "name": n} for l, n in pairs]


DOMAINS = "Comma-separated list of domains"
DATE = {"type": "string", "optional": True, "additionalParams": True}
# Tools backed by a web service (crate vibeflow-tools-native, module web).
def gmail_inputs():
    """One type at a time, its actions, and values that the model cannot change."""
    def actions(kind, *verbs):
        noun = kind.capitalize()
        return {"label": f"{noun} Actions", "name": f"{kind}Actions", "type": "multiOptions", "show": {"gmailType": [kind + "s"]},
                "options": [{"label": f"{v} {noun}{'s' if v == 'List' else ''}", "name": f"{v.lower()}{noun}{'s' if v == 'List' else ''}"} for v in verbs]}

    def value(kind, label, name, description, on, **more):
        return {"label": label, "name": name, "type": "string", "description": description, "optional": True, "additionalParams": True,
                "show": {f"{kind}Actions": on}, **more}

    def mail(kind, prefix, on, copies=True, suffix=""):
        people = "Recipient email address(es), comma-separated"
        rows = [
            value(kind, "To" + suffix, prefix + "To", people, on, placeholder="user1@example.com,user2@example.com"),
            value(kind, "Subject" + suffix, prefix + "Subject", "Email subject", on, placeholder="Email Subject"),
            value(kind, "Body" + suffix, prefix + "Body", "Email body content, as plain text or HTML", on, rows=4, placeholder="Email content")]
        if copies:
            rows += [value(kind, c, prefix + c.capitalize(), f"{c} email address(es), comma-separated", on, placeholder=f"{c.lower()}1@example.com,{c.lower()}2@example.com") for c in ("CC", "BCC")]
        return rows

    def limit(kind):
        return value(kind, "Max Results", kind + "MaxResults", f"Maximum number of {kind}s to return, 500 at most", [f"list{kind.capitalize()}s"], type="number", default=100)

    def query(kind):
        return value(kind, "Query", kind + "Query", "Search with the syntax of Gmail", [f"list{kind.capitalize()}s"], placeholder="is:unread from:example@gmail.com")

    def item(kind, *verbs):
        return value(kind, f"{kind.capitalize()} ID", kind + "Id", f"ID of the {kind}. Empty: the agent chooses.", [v + kind.capitalize() for v in verbs])

    def label_ids(kind):
        on = ["modify" + kind.capitalize()]
        return [value(kind, "Add Label IDs", kind + "AddLabelIds", "Comma-separated label IDs to add", on, placeholder="INBOX,STARRED"),
                value(kind, "Remove Label IDs", kind + "RemoveLabelIds", "Comma-separated label IDs to remove", on, placeholder="UNREAD,SPAM")]

    labelled = ["createLabel", "updateLabel"]
    return [
        cred("gmailOAuth2"),
        {"label": "Type", "name": "gmailType", "type": "options",
         "options": opt_pairs(("Drafts", "drafts"), ("Messages", "messages"), ("Labels", "labels"), ("Threads", "threads"))},
        actions("draft", "List", "Create", "Get", "Update", "Send", "Delete"),
        actions("message", "List", "Get", "Send", "Modify", "Trash", "Untrash", "Delete"),
        actions("label", "List", "Get", "Create", "Update", "Delete"),
        actions("thread", "List", "Get", "Modify", "Trash", "Untrash", "Delete"),
        limit("draft"), *mail("draft", "draft", ["createDraft"]), item("draft", "get", "update", "send", "delete"),
        *mail("draft", "draftUpdate", ["updateDraft"], copies=False, suffix=" (Update)"),
        limit("message"), query("message"), *mail("message", "message", ["sendMessage"]),
        item("message", "get", "modify", "trash", "untrash", "delete"), *label_ids("message"),
        value("label", "Label Name", "labelName", "Name of the label", labelled, placeholder="Important"),
        value("label", "Label Color", "labelColor", "Hex color. Gmail has a fixed palette: the nearest color is used.", labelled, placeholder="#16a766"),
        item("label", "get", "update", "delete"),
        limit("thread"), query("thread"), item("thread", "get", "modify", "trash", "untrash", "delete"), *label_ids("thread"),
    ]


def action_inputs(credential, type_input, kinds, rows):
    """Outlook, Teams, Google and Jira: a type (unless it is empty), its actions, and one input per value of an action.

    A row is: actions, name, label, description, then more properties."""
    owner = {a: kind for kind, _, actions in kinds for a, _ in actions}
    labels = {kind: label for kind, label, _ in kinds}
    out = [cred(credential)]
    if type_input:
        out.append({"label": "Type", "name": type_input, "type": "options", "options": opt_pairs(*((l, k) for k, l, _ in kinds))})
    names = {kind: f"{kind}Actions" if type_input else "actions" for kind in labels}
    typed = lambda kind: {type_input: [kind]} if type_input else {}
    for kind, label, actions in kinds:
        out.append({"label": f"{label} Actions".strip(), "name": names[kind], "type": "multiOptions", **({"show": typed(kind)} if type_input else {}),
                    "options": opt_pairs(*((l, a) for a, l in actions))})
    for on, name, label, description, more in rows:
        on = on.split()
        kind = owner[on[0]]
        assert all(owner[a] == kind for a in on) and kind in labels, name
        out.append({"label": label, "name": name, "type": "string", "description": description, "optional": True, "additionalParams": True,
                    "show": {**typed(kind), names[kind]: on}, **more})
    return out


CHOOSES = "Empty: the agent chooses."


def limit_row(action, title, what):
    return (action, "maxResults" + action[0].upper() + action[1:], f"Max Results [{title}]", f"Maximum number of {what} to return, 1000 at most", {"type": "number", "default": 50})


def outlook_inputs():
    def row(action, arg, label, description, **more):
        title = titles[action]
        return (action, arg + action[0].upper() + action[1:], f"{label} [{title}]", description, more)

    calendar = [("listCalendars", "List Calendars"), ("getCalendar", "Get Calendar"), ("createCalendar", "Create Calendar"), ("updateCalendar", "Update Calendar"),
                ("deleteCalendar", "Delete Calendar"), ("listEvents", "List Events"), ("getEvent", "Get Event"), ("createEvent", "Create Event"),
                ("updateEvent", "Update Event"), ("deleteEvent", "Delete Event")]
    message = [("listMessages", "List Messages"), ("getMessage", "Get Message"), ("createDraftMessage", "Create Draft Message"), ("sendMessage", "Send Message"),
               ("updateMessage", "Update Message"), ("deleteMessage", "Delete Message"), ("copyMessage", "Copy Message"), ("moveMessage", "Move Message"),
               ("replyMessage", "Reply to Message"), ("forwardMessage", "Forward Message")]
    titles = dict(calendar + message)
    ident = lambda action, arg, label: row(action, arg, label, CHOOSES)
    people = "Email address(es), comma-separated"
    folder = "ID of the folder, or inbox, archive, deleteditems..."
    text = "Content, as plain text or HTML"
    return action_inputs("microsoftOutlookOAuth2", "outlookType", [("calendar", "Calendar", calendar), ("message", "Message", message)], [
        limit_row("listCalendars", "List Calendars", "calendars"),
        ident("getCalendar", "calendarId", "Calendar ID"),
        row("createCalendar", "calendarName", "Calendar Name", "Name of the calendar", placeholder="My New Calendar"),
        ident("updateCalendar", "calendarId", "Calendar ID"),
        row("updateCalendar", "calendarName", "Calendar Name", "New name of the calendar"),
        ident("deleteCalendar", "calendarId", "Calendar ID"),
        row("listEvents", "calendarId", "Calendar ID", "Empty: the agent chooses, or the main calendar is used"),
        limit_row("listEvents", "List Events", "events"),
        row("listEvents", "startDateTime", "Start Date Time", "Start of the period, in ISO format", placeholder="2026-01-01T00:00:00Z"),
        row("listEvents", "endDateTime", "End Date Time", "End of the period, in ISO format", placeholder="2026-12-31T23:59:59Z"),
        ident("getEvent", "eventId", "Event ID"),
        row("createEvent", "subject", "Subject", "Title of the event", placeholder="Meeting Title"),
        row("createEvent", "body", "Body", "Description of the event", rows=3, placeholder="Meeting description"),
        row("createEvent", "startDateTime", "Start Date Time", "Start, in ISO format", placeholder="2026-01-15T10:00:00"),
        row("createEvent", "endDateTime", "End Date Time", "End, in ISO format", placeholder="2026-01-15T11:00:00"),
        row("createEvent", "timeZone", "Time Zone", "Time zone of the hours, for example Europe/Paris. Empty: the agent chooses, or UTC is used.", placeholder="UTC"),
        row("createEvent", "location", "Location", "Place of the event", placeholder="Conference Room A"),
        row("createEvent", "attendees", "Attendees", people + ". They receive an invitation.", placeholder="user1@example.com,user2@example.com"),
        ident("updateEvent", "eventId", "Event ID"),
        row("updateEvent", "subject", "Subject", "New title of the event"),
        ident("deleteEvent", "eventId", "Event ID"),
        limit_row("listMessages", "List Messages", "messages"),
        row("listMessages", "filter", "Filter", "OData filter", placeholder="isRead eq false"),
        ident("getMessage", "messageId", "Message ID"),
        *(row(a, arg, label, description, **more) for a, args in (("createDraftMessage", 5), ("sendMessage", 3)) for arg, label, description, more in (
            ("to", "To", people, {"placeholder": "user@example.com"}),
            ("subject", "Subject", "Subject of the message", {"placeholder": "Email Subject"}),
            ("body", "Body", text, {"rows": 4, "placeholder": "Email body content"}),
            ("cc", "CC", people, {"placeholder": "cc@example.com"}),
            ("bcc", "BCC", people, {"placeholder": "bcc@example.com"}))[:args]),
        ident("updateMessage", "messageId", "Message ID"),
        row("updateMessage", "isRead", "Is Read", "On: always marks as read. Off: the agent chooses.", type="boolean"),
        ident("deleteMessage", "messageId", "Message ID"),
        ident("copyMessage", "messageId", "Message ID"),
        row("copyMessage", "destinationFolderId", "Destination Folder ID", folder),
        ident("moveMessage", "messageId", "Message ID"),
        row("moveMessage", "destinationFolderId", "Destination Folder ID", folder),
        ident("replyMessage", "messageId", "Message ID"),
        row("replyMessage", "replyBody", "Reply Body", "Text of the answer", rows=4),
        ident("forwardMessage", "messageId", "Message ID"),
        row("forwardMessage", "forwardTo", "Forward To", people),
        row("forwardMessage", "forwardComment", "Forward Comment", "Text added before the message", rows=2),
    ])


def teams_inputs():
    channel = [("listChannels", "List Channels"), ("getChannel", "Get Channel"), ("createChannel", "Create Channel"), ("updateChannel", "Update Channel"),
               ("deleteChannel", "Delete Channel"), ("archiveChannel", "Archive Channel"), ("unarchiveChannel", "Unarchive Channel"),
               ("listChannelMembers", "List Channel Members"), ("addChannelMember", "Add Channel Member"), ("removeChannelMember", "Remove Channel Member")]
    chat = [("listChats", "List Chats"), ("getChat", "Get Chat"), ("createChat", "Create Chat"), ("updateChat", "Update Chat"), ("deleteChat", "Delete Chat"),
            ("listChatMembers", "List Chat Members"), ("addChatMember", "Add Chat Member"), ("removeChatMember", "Remove Chat Member"),
            ("pinMessage", "Pin Message"), ("unpinMessage", "Unpin Message")]
    message = [("listMessages", "List Messages"), ("getMessage", "Get Message"), ("sendMessage", "Send Message"), ("updateMessage", "Update Message"),
               ("deleteMessage", "Delete Message"), ("replyToMessage", "Reply to Message"), ("setReaction", "Set Reaction"), ("unsetReaction", "Unset Reaction"),
               ("getAllMessages", "Get All Messages")]
    team = "groupId in the link of the team. " + CHOOSES
    person = "ID or address of the person. " + CHOOSES
    closed, members, chat_members = "deleteChannel archiveChannel unarchiveChannel", "listChannelMembers addChannelMember removeChannelMember", "listChatMembers addChatMember removeChatMember"
    pins, reactions = "pinMessage unpinMessage", "setReaction unsetReaction"

    def place(actions, suffix, title, item=True):
        rows = [(actions, "chatChannelId" + suffix, f"Chat/Channel ID [{title}]", "ID of the chat or of the channel. " + CHOOSES, {}),
                (actions, "teamId" + suffix, f"Team ID [{title} - Channel Only]", "For a channel only: groupId in the link of the team", {})]
        return rows + ([(actions, "messageId" + suffix, f"Message ID [{title}]", CHOOSES, {})] if item else [])

    def body(action, suffix, title, name="messageBody", label="Message Body"):
        return (action, name + suffix, f"{label} [{title}]", "Text of the message", {"rows": 4})

    return action_inputs("microsoftTeamsOAuth2", "teamsType", [("channel", "Channel", channel), ("chat", "Chat", chat), ("chatMessage", "Chat Message", message)], [
        ("listChannels", "teamIdListChannels", "Team ID [List Channels]", team, {}),
        limit_row("listChannels", "List Channels", "channels"),
        ("getChannel", "teamIdGetChannel", "Team ID [Get Channel]", team, {}),
        ("getChannel", "channelIdGetChannel", "Channel ID [Get Channel]", CHOOSES, {}),
        ("createChannel", "teamIdCreateChannel", "Team ID [Create Channel]", team, {}),
        ("createChannel", "displayNameCreateChannel", "Display Name [Create Channel]", "Name of the channel, 50 characters at most", {"placeholder": "My New Channel"}),
        ("createChannel", "descriptionCreateChannel", "Description [Create Channel]", "Description of the channel", {"rows": 2, "placeholder": "Channel description"}),
        ("createChannel", "membershipTypeCreateChannel", "Membership Type [Create Channel]", "Empty: the agent chooses, or standard is used", {
            "type": "options", "options": opt_pairs(("Standard", "standard"), ("Private", "private"), ("Shared", "shared"))}),
        ("updateChannel", "teamIdUpdateChannel", "Team ID [Update Channel]", team, {}),
        ("updateChannel", "channelIdUpdateChannel", "Channel ID [Update Channel]", CHOOSES, {}),
        ("updateChannel", "displayNameUpdateChannel", "Display Name [Update Channel]", "New name of the channel", {}),
        (closed, "teamIdDeleteChannel", "Team ID [Delete/Archive Channel]", team, {}),
        (closed, "channelIdDeleteChannel", "Channel ID [Delete/Archive Channel]", CHOOSES, {}),
        (members, "teamIdChannelMembers", "Team ID [Channel Members]", team, {}),
        (members, "channelIdChannelMembers", "Channel ID [Channel Members]", CHOOSES, {}),
        ("addChannelMember removeChannelMember", "userIdChannelMember", "User ID [Add/Remove Channel Member]", person, {}),
        limit_row("listChats", "List Chats", "chats"),
        ("getChat", "chatIdGetChat", "Chat ID [Get Chat]", CHOOSES, {}),
        ("createChat", "chatTypeCreateChat", "Chat Type [Create Chat]", "Empty: the agent chooses, or a group is created", {
            "type": "options", "options": opt_pairs(("One on One", "oneOnOne"), ("Group", "group"))}),
        ("createChat", "topicCreateChat", "Topic [Create Chat]", "Subject, for a group only", {"placeholder": "Chat topic"}),
        ("createChat", "membersCreateChat", "Members [Create Chat]", "IDs or addresses of the other persons, comma-separated", {"placeholder": "user1@example.com,user2@example.com"}),
        ("updateChat", "chatIdUpdateChat", "Chat ID [Update Chat]", CHOOSES, {}),
        ("updateChat", "topicUpdateChat", "Topic [Update Chat]", "New subject of the chat", {}),
        ("deleteChat", "chatIdDeleteChat", "Chat ID [Delete Chat]", "Microsoft reserves this action to the administrators of the organization", {}),
        (chat_members, "chatIdChatMembers", "Chat ID [Chat Members]", CHOOSES, {}),
        ("addChatMember removeChatMember", "userIdChatMember", "User ID [Add/Remove Chat Member]", person, {}),
        (pins, "chatIdPinMessage", "Chat ID [Pin/Unpin Message]", CHOOSES, {}),
        (pins, "messageIdPinMessage", "Message ID [Pin/Unpin Message]", CHOOSES, {}),
        *place("listMessages", "ListMessages", "List Messages", item=False),
        limit_row("listMessages", "List Messages", "messages"),
        *place("getMessage", "GetMessage", "Get Message"),
        *place("sendMessage", "SendMessage", "Send Message", item=False),
        body("sendMessage", "SendMessage", "Send Message"),
        ("sendMessage", "contentTypeSendMessage", "Content Type [Send Message]", "Empty: chosen from the content", {"type": "options", "options": opt_pairs(("Text", "text"), ("HTML", "html"))}),
        *place("updateMessage", "UpdateMessage", "Update Message"),
        body("updateMessage", "UpdateMessage", "Update Message"),
        *place("deleteMessage", "DeleteMessage", "Delete Message"),
        *place("replyToMessage", "ReplyMessage", "Reply to Message"),
        body("replyToMessage", "ReplyMessage", "Reply to Message", "replyBody", "Reply Body"),
        *place(reactions, "Reaction", "Set/Unset Reaction"),
        (reactions, "reactionTypeSetReaction", "Reaction Type [Set/Unset Reaction]", "Empty: the agent chooses", {
            "type": "options", "options": opt_pairs(*((r.capitalize(), r) for r in ("like", "heart", "laugh", "surprised", "sad", "angry")))}),
        limit_row("getAllMessages", "Get All Messages", "messages"),
    ])


def title_case(*actions):
    """Actions with the label made from their name."""
    return [(a, re.sub("([A-Z])", r" \1", a[0].upper() + a[1:]).strip()) for a in actions]


SWITCH = {"type": "boolean"}


def choice(*names, **more):
    return {"type": "options", "options": opt_pairs(*names), **more}


def google_calendar_inputs():
    events = title_case("listEvents", "createEvent", "getEvent", "updateEvent", "deleteEvent", "quickAddEvent")
    calendars = title_case("listCalendars", "createCalendar", "getCalendar", "updateCalendar", "deleteCalendar", "clearCalendar")
    write, make = "createEvent updateEvent", "createCalendar updateCalendar"
    hour = "in ISO format. Without an offset, the time zone of the calendar is used."
    return action_inputs("googleCalendarOAuth2", "calendarType", [("event", "Event", events), ("calendar", "Calendar", calendars), ("freebusy", "Freebusy", title_case("queryFreebusy"))], [
        (" ".join(a for a, _ in events), "calendarId", "Calendar ID", "primary is the main calendar. " + CHOOSES, {"default": "primary"}),
        ("getEvent updateEvent deleteEvent", "eventId", "Event ID", CHOOSES, {}),
        (write, "summary", "Summary", "Title of the event", {}),
        (write, "description", "Description", "Description of the event", {"rows": 3}),
        (write, "location", "Location", "Place of the event", {}),
        (write, "startDateTime", "Start Date Time", "Start of the event, " + hour, {"placeholder": "2026-01-15T10:00:00"}),
        (write, "endDateTime", "End Date Time", "End of the event, in the same format", {"placeholder": "2026-01-15T11:00:00"}),
        (write, "timeZone", "Time Zone", "Time zone of the hours. Empty: the agent chooses, or the one of the calendar is used.", {"placeholder": "Europe/Paris"}),
        (write, "allDay", "All Day Event", "The event lasts whole days", SWITCH),
        (write, "startDate", "Start Date", "First day, for an event of whole days", {"placeholder": "2026-01-15"}),
        (write, "endDate", "End Date", "Day after the last day. Empty: the event lasts one day.", {"placeholder": "2026-01-16"}),
        (write, "attendees", "Attendees", "Email addresses, comma-separated. In a change, they replace the whole list.", {"placeholder": "user1@example.com,user2@example.com"}),
        (write + " deleteEvent", "sendUpdates", "Send Updates to", "Attendees told by email. Empty: the agent chooses, or all of them are.",
         choice(("All", "all"), ("External Only", "externalOnly"), ("None", "none"))),
        (write, "recurrence", "Recurrence Rules", "Repetition of the event, one rule per line", {"rows": 2, "placeholder": "RRULE:FREQ=WEEKLY;COUNT=10"}),
        (write, "reminderMinutes", "Reminder Minutes", "Minutes between the reminder and the event", {"type": "number"}),
        (write, "visibility", "Visibility", "Who sees the details of the event", choice(("Default", "default"), ("Public", "public"), ("Private", "private"), ("Confidential", "confidential"))),
        ("quickAddEvent", "quickAddText", "Quick Add Text", "Sentence that says what and when", {"placeholder": "Lunch with Ada tomorrow at 12pm"}),
        ("listEvents", "timeMin", "Time Min", "Start of the period, " + hour, {"placeholder": "2026-01-01T00:00:00"}),
        ("listEvents", "timeMax", "Time Max", "End of the period, in the same format", {"placeholder": "2026-12-31T23:59:59"}),
        ("listEvents", "maxResults", "Max Results", "Maximum number of events to return, 2500 at most", {"type": "number", "default": 250}),
        ("listEvents", "singleEvents", "Single Events", "Gives every occurrence of a series", {"type": "boolean", "default": True}),
        ("listEvents", "orderBy", "Order By", "Order of the events", choice(("Start Time", "startTime"), ("Updated", "updated"))),
        ("listEvents", "query", "Query", "Words to search for", {}),
        ("getCalendar updateCalendar deleteCalendar clearCalendar", "calendarIdForCalendar", "Calendar ID", CHOOSES, {}),
        (make, "calendarSummary", "Calendar Summary", "Name of the calendar", {}),
        (make, "calendarDescription", "Calendar Description", "Description of the calendar", {"rows": 3}),
        (make, "calendarLocation", "Calendar Location", "Place of the calendar", {}),
        (make, "calendarTimeZone", "Calendar Time Zone", "Time zone of the calendar", {"placeholder": "Europe/Paris"}),
        ("listCalendars", "showHidden", "Show Hidden", "Gives the hidden calendars too", SWITCH),
        ("listCalendars", "minAccessRole", "Min Access Role", "Least right of the account on the calendars",
         choice(("Free/Busy Reader", "freeBusyReader"), ("Reader", "reader"), ("Writer", "writer"), ("Owner", "owner"))),
        ("queryFreebusy", "freebusyTimeMin", "Time Min", "Start of the period, in ISO format. Without an offset, the time zone of the main calendar is used.", {"placeholder": "2026-01-15T08:00:00"}),
        ("queryFreebusy", "freebusyTimeMax", "Time Max", "End of the period, in the same format", {"placeholder": "2026-01-15T18:00:00"}),
        ("queryFreebusy", "calendarIds", "Calendar IDs", "IDs or email addresses, comma-separated. Empty: the agent chooses, or the main calendar is read.", {"placeholder": "primary,user@example.com"}),
        ("queryFreebusy", "groupExpansionMax", "Group Expansion Max", "Maximum number of members read in a group, 100 at most", {"type": "number"}),
        ("queryFreebusy", "calendarExpansionMax", "Calendar Expansion Max", "Maximum number of calendars read, 50 at most", {"type": "number"}),
    ])


def google_drive_inputs():
    files = title_case("listFiles", "getFile", "createFile", "updateFile", "deleteFile", "copyFile", "downloadFile")
    folders = title_case("createFolder", "listFolderContents", "deleteFolder")
    search, share = title_case("searchFiles"), title_case("shareFile", "getPermissions", "removePermission")
    every = lambda kind: " ".join(a for a, _ in kind)
    ident = "ID or address of the {}. " + CHOOSES
    order = lambda on: (on, "orderBy", "Order By", "Order of the results", choice(
        ("Name", "name"), ("Created Time", "createdTime"), ("Modified Time", "modifiedTime"), ("Size", "quotaBytesUsed"), ("Folder", "folder")))
    limit = lambda on: (on, "maxResults", "Max Results", "Maximum number of results to return, 1000 at most", {"type": "number", "default": 10})
    drives = lambda on: (on, "includeItemsFromAllDrives", "Include Items From All Drives", "Searches the shared drives too", SWITCH)
    lists = [line(on) for on in ("listFiles", "listFolderContents", "searchFiles") for line in (limit, order, drives)]
    return action_inputs("googleDriveOAuth2", "driveType", [("file", "File", files), ("folder", "Folder", folders), ("search", "Search", search), ("share", "Share", share)], [
        ("getFile updateFile deleteFile copyFile downloadFile", "fileId", "File ID", ident.format("file"), {}),
        (every(share), "fileId", "File ID", ident.format("file or folder to share"), {}),
        ("listFolderContents deleteFolder", "folderId", "Folder ID", ident.format("folder"), {}),
        ("removePermission", "permissionId", "Permission ID", CHOOSES, {}),
        ("createFile copyFile", "fileName", "File Name", "Name of the file", {"placeholder": "notes.md"}),
        ("createFolder", "fileName", "Folder Name", "Name of the folder", {}),
        ("createFile", "fileContent", "File Content", "Content, as text", {"rows": 4}),
        ("createFile", "mimeType", "MIME Type", "Text type, or application/vnd.google-apps.document for a Google document. Empty: the agent chooses, or the name of the file decides.", {"placeholder": "text/plain"}),
        ("createFile copyFile", "parentFolderId", "Parent Folder ID", "ID or address of the folder that receives the file", {}),
        ("createFolder", "parentFolderId", "Parent Folder ID", "ID or address of the folder that receives the new one", {}),
        ("createFile updateFile", "description", "File Description", "Description of the file", {}),
        ("createFolder", "description", "Folder Description", "Description of the folder", {}),
        ("searchFiles", "searchQuery", "Search Query", "Search with the syntax of Google Drive", {"placeholder": "name contains 'report'"}),
        *lists,
        ("shareFile", "shareRole", "Share Role", "Right given to the person", choice(("Reader", "reader"), ("Writer", "writer"), ("Commenter", "commenter"), ("Owner", "owner"))),
        ("shareFile", "shareType", "Share Type", "Anyone: every person who has the link", choice(("User", "user"), ("Group", "group"), ("Domain", "domain"), ("Anyone", "anyone"))),
        ("shareFile", "emailAddress", "Email Address", "Address of the user or of the group", {"placeholder": "user@example.com"}),
        ("shareFile", "domainName", "Domain Name", "For the type Domain", {"placeholder": "example.com"}),
        ("shareFile", "sendNotificationEmail", "Send Notification Email", "Tells the person by email. Google always does it for a new owner.", {"type": "boolean", "default": True}),
        ("shareFile", "emailMessage", "Email Message", "Text added to the email", {"rows": 3}),
        *[(every(kind), "supportsAllDrives", "Supports All Drives", "Accepts the files of the shared drives", SWITCH) for kind in (files, folders, search, share)],
        ("listFiles getFile", "fields", "Fields", "Fields to give instead of the usual ones: files(id,name) for a list, id,name for a file", {"placeholder": "files(id,name,mimeType)"}),
        ("downloadFile", "acknowledgeAbuse", "Acknowledge Abuse", "Reads a file even when Google reports it as dangerous", SWITCH),
    ])


def google_docs_inputs():
    actions = title_case("createDocument", "getDocument", "updateDocument", "insertText", "replaceText", "appendText", "getTextContent", "insertImage", "createTable")
    number = {"type": "number"}
    return action_inputs("googleDocsOAuth2", "", [("", "", actions)], [
        (" ".join(a for a, _ in actions if a != "createDocument"), "documentId", "Document ID", "ID or address of the document. " + CHOOSES, {}),
        ("createDocument", "title", "Title", "Title of the document", {}),
        ("createDocument updateDocument insertText appendText", "text", "Text", "Text to insert or to add at the end", {"rows": 4}),
        ("updateDocument insertText insertImage createTable", "index", "Index", "Position of what is inserted, 1 for the beginning. Empty: the agent chooses, or 1 is used.", {**number, "placeholder": "1"}),
        ("updateDocument replaceText", "replaceText", "Replace Text", "Text to look for in the whole document", {}),
        ("updateDocument replaceText", "newText", "New Text", "Text put in its place", {}),
        ("updateDocument replaceText", "matchCase", "Match Case", "Capitals and small letters differ", {"type": "boolean", "default": False}),
        ("createDocument updateDocument insertImage", "imageUrl", "Image URL", "Public address of a PNG, JPEG or GIF image", {"placeholder": "https://example.com/image.png"}),
        ("createDocument updateDocument createTable", "rows", "Table Rows", "Number of rows of the table", number),
        ("createDocument updateDocument createTable", "columns", "Table Columns", "Number of columns of the table", number),
        ("getDocument getTextContent", "includeTabsContent", "Include Tabs Content", "Reads every tab of the document. Off: the first one only.", {"type": "boolean", "default": False}),
    ])


def google_sheets_inputs():
    sheets = title_case("createSpreadsheet", "getSpreadsheet", "updateSpreadsheet")
    values = title_case("getValues", "updateValues", "appendValues", "clearValues", "batchGetValues", "batchUpdateValues", "batchClearValues")
    read, write = "getValues batchGetValues", "updateValues appendValues batchUpdateValues"
    ident = "ID or address of the spreadsheet. " + CHOOSES
    return action_inputs("googleSheetsOAuth2", "sheetsType", [("spreadsheet", "Spreadsheet", sheets), ("values", "Values", values)], [
        ("getSpreadsheet updateSpreadsheet", "spreadsheetId", "Spreadsheet ID", ident, {}),
        (" ".join(a for a, _ in values), "spreadsheetId", "Spreadsheet ID", ident, {}),
        ("createSpreadsheet updateSpreadsheet", "title", "Title", "Title of the spreadsheet", {}),
        ("createSpreadsheet", "sheetCount", "Sheet Count", "Number of sheets. Empty: the agent chooses, or 1 is used.", {"type": "number", "placeholder": "1"}),
        ("getValues updateValues appendValues clearValues", "range", "Range", "Cells to read or write, or table to complete", {"placeholder": "Sheet1!A1:C10"}),
        ("batchGetValues batchClearValues", "ranges", "Ranges", "Several ranges, comma-separated", {"placeholder": "Sheet1!A1:B2,Sheet2!C1:C9"}),
        (write, "values", "Values", "Rows as JSON. Batch Update Values: a list of ranges with their rows, such as [{\"range\": \"A1:B1\", \"values\": [[1, 2]]}].",
         {"rows": 4, "placeholder": '[["Name", "Total"], ["Ada", 12]]'}),
        (write, "valueInputOption", "Value Input Option", "User Entered: dates and formulas are understood as if typed", choice(("Raw", "RAW"), ("User Entered", "USER_ENTERED"), default="USER_ENTERED")),
        (read, "valueRenderOption", "Value Render Option", "How the values are given",
         choice(("Formatted Value", "FORMATTED_VALUE"), ("Unformatted Value", "UNFORMATTED_VALUE"), ("Formula", "FORMULA"), default="FORMATTED_VALUE")),
        (read, "dateTimeRenderOption", "Date Time Render Option", "How the dates are given, unless the values are formatted",
         choice(("Serial Number", "SERIAL_NUMBER"), ("Formatted String", "FORMATTED_STRING"), default="FORMATTED_STRING")),
        ("appendValues", "insertDataOption", "Insert Data Option", "Where the new rows go", choice(("Overwrite", "OVERWRITE"), ("Insert Rows", "INSERT_ROWS"), default="OVERWRITE")),
        ("getSpreadsheet", "includeGridData", "Include Grid Data", "Gives the content of the cells too", {"type": "boolean", "default": False}),
        (read + " " + write, "majorDimension", "Major Dimension", "What each inner list is", choice(("Rows", "ROWS"), ("Columns", "COLUMNS"), default="ROWS")),
    ])


def jira_inputs():
    issues = title_case("listIssues", "createIssue", "getIssue", "updateIssue", "deleteIssue", "assignIssue", "transitionIssue")
    comments = title_case("listComments", "createComment", "getComment", "updateComment", "deleteComment")
    users = title_case("searchUsers", "getUser", "createUser", "updateUser", "deleteUser")
    write = "createIssue updateIssue"
    connect, kind, *rest = action_inputs("", "jiraType", [("issue", "Issue", issues), ("comment", "Comment", comments), ("user", "User", users)], [
        ("listIssues createIssue", "projectKey", "Project Key", "Key of the project. " + CHOOSES, {"placeholder": "PROJ"}),
        ("createIssue", "issueType", "Issue Type", "Type of the new issue, as named in the project", {"placeholder": "Bug, Task, Story"}),
        (write, "issueSummary", "Summary", "Title of the issue", {}),
        (write, "issueDescription", "Description", "Description of the issue, in plain text", {"rows": 3}),
        (write, "issuePriority", "Priority", "Name of the priority", {"placeholder": "Highest, High, Medium, Low, Lowest"}),
        ("getIssue updateIssue deleteIssue assignIssue transitionIssue", "issueKey", "Issue Key", CHOOSES, {"placeholder": "PROJ-123"}),
        ("assignIssue " + write, "assigneeAccountId", "Assignee Account ID", "Account ID of the person, or user name for a Jira server. -1: the default person of the project; none: nobody.", {}),
        ("transitionIssue", "transitionId", "Transition ID", "ID or name of the transition, or new status", {}),
        ("listIssues", "jqlQuery", "JQL Query", "Conditions of the search, added to the project", {"placeholder": 'status = "To Do" ORDER BY created DESC'}),
        ("listIssues", "issueMaxResults", "Max Results", "Maximum number of issues to return, 1000 at most", {"type": "number", "default": 50}),
        (" ".join(a for a, _ in comments), "commentIssueKey", "Issue Key (for Comments)", CHOOSES, {"placeholder": "PROJ-123"}),
        ("createComment updateComment", "commentText", "Comment Text", "Plain text of the comment", {"rows": 3}),
        ("getComment updateComment deleteComment", "commentId", "Comment ID", CHOOSES, {}),
        ("searchUsers", "userQuery", "Search Query", "Beginning of the name or of the email address", {"placeholder": "john.doe"}),
        ("getUser updateUser deleteUser", "userAccountId", "Account ID", "Account ID of the user, or user name for a Jira server", {}),
        ("createUser updateUser", "userEmail", "Email Address", "Email address of the user. Jira Cloud does not let a program change it.", {"placeholder": "user@example.com"}),
        ("createUser updateUser", "userDisplayName", "Display Name", "Full name of the user, for a Jira server", {}),
        ("searchUsers", "userMaxResults", "User Max Results", "Maximum number of users to return, 1000 at most", {"type": "number", "default": 50}),
    ])
    # The types are in the plural, their lists of actions are not.
    kind["options"] = opt_pairs(("Issues", "issues"), ("Issue Comments", "comments"), ("Users", "users"))
    for i in rest:
        i["show"]["jiraType"] = [i["show"]["jiraType"][0] + "s"]
    return [cred("jiraApi", "jiraApiBearerToken"),
            {"label": "Host", "name": "jiraHost", "type": "string", "placeholder": "https://example.atlassian.net"},
            {"label": "Enable SSL Certificate", "name": "enableSSL", "type": "boolean", "default": False, "optional": True, "description": "For a Jira server whose certificate comes from a private authority"},
            {"label": "SSL Certificate", "name": "caFile", "type": "file", "fileType": ".pem, .crt", "optional": True, "show": {"enableSSL": True}, "description": "Certificate of this authority. It is saved in the flow."},
            kind, *rest]


def stripe_inputs():
    """One list of actions per kind of object. Stripe gives no way to create nor change a balance."""
    lists = [("Payment Links", "paymentLinks"), ("Products", "products"), ("Prices", "prices"), ("Balance", "balance"),
             ("Invoice Items", "invoiceItems"), ("Invoices", "invoices"), ("Customers", "customers")]
    every = opt_pairs(("Create", "create"), ("Update", "update"), ("Read", "read"))
    return [cred("stripeApi"), *({"label": label, "name": name, "type": "multiOptions", "optional": True, "additionalParams": True,
                                  "options": every[2:] if name == "balance" else every} for label, name in lists)]


OPENAPI_CODE = """const response = await fetch($url, $options);
const text = await response.text();
return response.ok ? text : `HTTP ${response.status} ${response.statusText}\\n${text}`;
"""


def openapi_inputs():
    by = lambda kind: {"show": {"inputType": [kind]}}
    return [
        {"label": "Input Type", "name": "inputType", "type": "options", "options": opt_pairs(("Upload File", "file"), ("Provide Link", "link")), "default": "file", "description": "Where the OpenAPI file comes from"},
        {"label": "OpenAPI File", "name": "openApiFile", "type": "file", "fileType": ".yaml,.yml,.json", "multiple": False, "description": "OpenAPI 3 file, in YAML or JSON. It is saved in the flow.", **by("file")},
        {"label": "OpenAPI Link", "name": "openApiLink", "type": "string", "placeholder": "https://api.example.com/openapi.yaml", "acceptVariable": True, "description": "Address of an OpenAPI 3 file, in YAML or JSON. It is read again at each run.", **by("link")},
        {"label": "Server", "name": "selectedServer", "type": "asyncOptions", "loadMethod": "listServers", "freeSolo": True, "optional": True, "description": "Address of the service: one of those of the file, or another one. Empty: the first of the file."},
        {"label": "Available Endpoints", "name": "selectedEndpoints", "type": "asyncMultiOptions", "loadMethod": "listEndpoints", "description": "Operations given to the agent, one function each. None: all of them. A Tool node needs a choice."},
        {"label": "Return Direct", "name": "returnDirect", "type": "boolean", "optional": True, "description": "The result is the answer of the agent, without another call to the model"},
        {"label": "Headers", "name": "headers", "type": "json", "acceptVariable": True, "optional": True, "additionalParams": True, "description": 'Headers sent with every request, for example {"Authorization": "Bearer {{$vars.token}}"}'},
        {"label": "Remove null parameters", "name": "removeNulls", "type": "boolean", "optional": True, "description": "Remove the arguments whose value is null"},
        {"label": "Custom Code", "name": "customCode", "type": "code", "codeExample": OPENAPI_CODE, "default": OPENAPI_CODE, "optional": True, "additionalParams": True,
         "description": "JavaScript that sends the request and returns a text. Variables: $url, $options, $PathParameters, $QueryParameters, $HeaderParameters, $RequestBody, $flow.sessionId, $flow.chatId, $flow.chatflowId, $flow.input, $flow.state, $vars.NAME."},
    ]


AWS_REGION = {"label": "AWS Region", "name": "region", "type": "options", "freeSolo": True, "default": "us-east-1", "options": [{"label": r, "name": r} for r in AWS_REGIONS]}
SERVICE_TOOLS = [
    ("openAPIToolkit", "OpenAPI Toolkit", openapi_inputs()),
    ("webBrowser", "Web Browser", [
        {"label": "Language Model", "name": "webBrowserModel", "type": "asyncOptions", "loadMethod": "listModels", "loadConfig": True, "description": "Reads the page: summary, or answer to what the agent looks for"},
        {"label": "Embeddings", "name": "webBrowserEmbeddings", "type": "asyncOptions", "loadMethod": "listEmbeddings", "loadConfig": True, "description": "Finds the useful passages of a long page"}]),
    ("codeInterpreterE2B", "Code Interpreter by E2B", [
        cred("E2BApi"),
        {"label": "Tool Name", "name": "toolName", "type": "string", "default": "code_interpreter", "description": "Name of the tool given to the agent"},
        {"label": "Tool Description", "name": "toolDesc", "type": "string", "rows": 4, "optional": True, "description": "Tells the agent when and how to use this tool", "placeholder": "Runs Python code in an isolated sandbox and returns what it prints"}]),
    ("awsDynamoDBKVStorage", "AWS DynamoDB KV Storage", [
        cred("awsApi"), AWS_REGION,
        {"label": "DynamoDB Table", "name": "tableName", "type": "asyncOptions", "loadMethod": "listTables", "description": "Only the tables with a partition key pk and a sort key sk, both of the type String"},
        {"label": "Key Prefix", "name": "keyPrefix", "type": "string", "optional": True, "additionalParams": True, "placeholder": "myapp", "description": "Put before the keys, to share a table: myapp#key"},
        {"label": "Operation", "name": "operation", "type": "options", "default": "store", "options": [
            {"label": "Store", "name": "store", "description": "Keeps a text under a key. The previous versions stay available."},
            {"label": "Retrieve", "name": "retrieve", "description": "Reads the text of a key, or one of its previous versions"}]}]),
    ("awsSNS", "AWS SNS", [
        cred("awsApi"), AWS_REGION,
        {"label": "SNS Topic", "name": "topicArn", "type": "asyncOptions", "loadMethod": "listTopics", "description": "Topic that receives the messages of the agent"}]),
    ("composio", "Composio", [
        cred("composioApi"),
        {"label": "App Name", "name": "appName", "type": "asyncOptions", "loadMethod": "listApps", "description": "App whose actions are given to the agent"},
        {"label": "Connected Account", "name": "connectedAccountId", "type": "asyncOptions", "loadMethod": "listConnections", "optional": True, "description": "Account of the app, connected in the Composio dashboard. Not needed for an app without authentication."},
        {"label": "Actions to Use", "name": "actions", "type": "asyncMultiOptions", "loadMethod": "listActions", "description": "Actions given to the agent, one function each"}]),
    ("gmail", "Gmail", gmail_inputs()),
    ("microsoftOutlook", "Microsoft Outlook", outlook_inputs()),
    ("microsoftTeams", "Microsoft Teams", teams_inputs()),
    ("googleCalendarTool", "Google Calendar", google_calendar_inputs()),
    ("googleDriveTool", "Google Drive", google_drive_inputs()),
    ("googleDocsTool", "Google Docs", google_docs_inputs()),
    ("googleSheetsTool", "Google Sheets", google_sheets_inputs()),
    ("jiraTool", "Jira", jira_inputs()),
    ("stripeAgentTool", "StripeAgentTool", stripe_inputs()),
    ("tavilyAPI", "Tavily API", [
        cred("tavilyApi"),
        {"label": "Topic", "name": "topic", "type": "options", "options": opt_pairs(("General", "general"), ("News", "news")), "default": "general", "optional": True, "additionalParams": True},
        {"label": "Search Depth", "name": "searchDepth", "type": "options", "options": opt_pairs(("Basic", "basic"), ("Advanced", "advanced")), "default": "basic", "optional": True, "additionalParams": True},
        {"label": "Chunks Per Source", "name": "chunksPerSource", "type": "number", "default": 3, "optional": True, "additionalParams": True, "description": "Used with the advanced search depth"},
        {"label": "Max Results", "name": "maxResults", "type": "number", "default": 5, "optional": True, "additionalParams": True},
        {"label": "Time Range", "name": "timeRange", "type": "options", "options": opt_pairs(("Day", "day"), ("Week", "week"), ("Month", "month"), ("Year", "year")), "optional": True, "additionalParams": True},
        {"label": "Days", "name": "days", "type": "number", "default": 7, "optional": True, "additionalParams": True, "description": "Used with the news topic"},
        {"label": "Include Answer", "name": "includeAnswer", "type": "boolean", "default": False, "optional": True, "additionalParams": True},
        {"label": "Include Raw Content", "name": "includeRawContent", "type": "boolean", "default": False, "optional": True, "additionalParams": True},
        {"label": "Include Images", "name": "includeImages", "type": "boolean", "default": False, "optional": True, "additionalParams": True},
        {"label": "Include Image Descriptions", "name": "includeImageDescriptions", "type": "boolean", "default": False, "optional": True, "additionalParams": True},
        {"label": "Include Domains", "name": "includeDomains", "type": "string", "optional": True, "additionalParams": True, "description": DOMAINS},
        {"label": "Exclude Domains", "name": "excludeDomains", "type": "string", "optional": True, "additionalParams": True, "description": DOMAINS}]),
    ("braveSearchAPI", "BraveSearch API", [cred("braveSearchApi")]),
    ("serper", "Serper", [cred("serperApi")]),
    ("serpAPI", "Serp API", [cred("serpApi")]),
    ("searchAPI", "SearchApi", [cred("searchApi")]),
    ("exaSearch", "Exa Search", [
        cred("exaSearchApi"),
        {"label": "Tool Description", "name": "description", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "description": "Tells the agent when to use this tool"},
        {"label": "Num of Results", "name": "numResults", "type": "number", "default": 10, "optional": True, "additionalParams": True},
        {"label": "Search Type", "name": "type", "type": "options", "options": opts("keyword", "neural", "auto"), "optional": True, "additionalParams": True},
        {"label": "Use Auto Prompt", "name": "useAutoprompt", "type": "boolean", "optional": True, "additionalParams": True},
        {"label": "Category (Beta)", "name": "category", "type": "options", "options": opts("company", "research paper", "news", "github", "tweet", "movie", "song", "pdf", "personal site", "linkedin profile", "financial report"), "optional": True, "additionalParams": True},
        {"label": "Include Domains", "name": "includeDomains", "type": "string", "optional": True, "additionalParams": True, "description": DOMAINS},
        {"label": "Exclude Domains", "name": "excludeDomains", "type": "string", "optional": True, "additionalParams": True, "description": DOMAINS},
        {"label": "Start Crawl Date", "name": "startCrawlDate", "placeholder": "2023-01-01T00:00:00.000Z", **DATE},
        {"label": "End Crawl Date", "name": "endCrawlDate", "placeholder": "2023-12-31T00:00:00.000Z", **DATE},
        {"label": "Start Published Date", "name": "startPublishedDate", "placeholder": "2023-01-01T00:00:00.000Z", **DATE},
        {"label": "End Published Date", "name": "endPublishedDate", "placeholder": "2023-12-31T00:00:00.000Z", **DATE}]),
    ("googleCustomSearch", "Google Custom Search", [cred("googleCustomSearchApi")]),
    ("searXNG", "SearXNG", [
        {"label": "Base URL", "name": "apiBase", "type": "string", "default": "http://localhost:8080"},
        {"label": "Tool Name", "name": "toolName", "type": "string", "default": "searxng_search", "optional": True, "additionalParams": True},
        {"label": "Tool Description", "name": "toolDescription", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "description": "Tells the agent when to use this tool"},
        {"label": "Headers", "name": "headers", "type": "json", "optional": True, "additionalParams": True},
        {"label": "Format", "name": "format", "type": "options", "options": opt_pairs(("JSON", "json"), ("HTML", "html")), "default": "json", "optional": True, "additionalParams": True},
        {"label": "Categories", "name": "categories", "type": "string", "optional": True, "additionalParams": True, "description": "Comma-separated list of the search categories"},
        {"label": "Engines", "name": "engines", "type": "string", "optional": True, "additionalParams": True, "description": "Comma-separated list of the search engines"},
        {"label": "Language", "name": "language", "type": "string", "optional": True, "additionalParams": True, "placeholder": "en"},
        {"label": "Page No.", "name": "pageno", "type": "number", "optional": True, "additionalParams": True},
        {"label": "Time Range", "name": "time_range", "type": "string", "optional": True, "additionalParams": True, "description": "day, month or year"},
        {"label": "Safe Search", "name": "safesearch", "type": "number", "optional": True, "additionalParams": True, "description": "0, 1 or 2"}]),
    ("wolframAlpha", "WolframAlpha", [cred("wolframAlphaAppId")]),
    ("arxiv", "Arxiv", [
        {"label": "Name", "name": "arxivName", "type": "string", "default": "arxiv_search", "optional": True, "additionalParams": True},
        {"label": "Description", "name": "arxivDescription", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "description": "Tells the agent when to use this tool"},
        {"label": "Top K Results", "name": "topKResults", "type": "number", "default": "3", "optional": True, "additionalParams": True},
        {"label": "Max Query Length", "name": "maxQueryLength", "type": "number", "default": "300", "optional": True, "additionalParams": True},
        {"label": "Max Content Length", "name": "docContentCharsMax", "type": "number", "default": "10000", "optional": True, "additionalParams": True},
        {"label": "Load Full Content", "name": "loadFullContent", "type": "boolean", "default": False, "optional": True, "additionalParams": True, "description": "Downloads the PDF of each paper and reads its text"},
        {"label": "Continue On Failure", "name": "continueOnFailure", "type": "boolean", "default": False, "optional": True, "additionalParams": True, "description": "Keeps the summary when a PDF cannot be read"}]),
    ("webScraperTool", "Web Scraper Tool", [
        {"label": "Scraping Mode", "name": "scrapeMode", "type": "options", "options": opt_pairs(("Recursive Link Following", "recursive"), ("Sitemap", "sitemap")), "default": "recursive", "additionalParams": True, "optional": True, "description": "Follow the links of the pages, or read the pages of sitemap.xml. A site without a sitemap is read by its links."},
        {"label": "Max Depth", "name": "maxDepth", "type": "number", "default": 1, "optional": True, "additionalParams": True, "description": "Levels of links to follow: 1 reads only the given page"},
        {"label": "Max Pages", "name": "maxPages", "type": "number", "default": 10, "optional": True, "additionalParams": True, "description": "Leave empty for no limit"},
        {"label": "Timeout (s)", "name": "timeoutS", "type": "number", "default": 60, "optional": True, "additionalParams": True, "description": "Longest wait for each page"},
        {"label": "Tool Description", "name": "description", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "description": "Tells the agent when to use this tool"}]),
    ("jsonPathExtractor", "JSON Path Extractor", [
        {"label": "JSON Path", "name": "path", "type": "string", "placeholder": "data.items[0].name", "description": "Dot path with array indexes"},
        {"label": "Return Null on Error", "name": "returnNullOnError", "type": "boolean", "default": False, "optional": True}]),
]

def request_tool(verb):
    has_body = verb in ("Post", "Put")
    pre = f"requests{verb}"
    inputs = [
        {"label": "URL", "name": f"{pre}Url", "type": "string", "acceptVariable": True, "optional": True, "description": "Leave empty to let the agent choose the URL"},
        {"label": "Name", "name": f"{pre}Name", "type": "string", "default": f"requests_{verb.lower()}", "optional": True, "additionalParams": True},
        {"label": "Description", "name": f"{pre}Description", "type": "string", "rows": 4, "optional": True, "additionalParams": True, "description": "Tells the agent when to use this tool"},
        {"label": "Headers", "name": f"{pre}Headers", "type": "string", "rows": 4, "acceptVariable": True, "optional": True, "additionalParams": True, "placeholder": '{"Authorization": "Bearer <token>"}'},
    ]
    if has_body:
        inputs.append({"label": "Body", "name": f"request{verb}Body", "type": "string", "rows": 4, "acceptVariable": True, "optional": True, "additionalParams": True, "description": "JSON merged with the fields given by the agent"})
    inputs.append({"label": "Body Schema" if has_body else "Query Params Schema", "name": f"{pre}BodySchema" if has_body else f"{pre}QueryParamsSchema", "type": "code", "optional": True, "additionalParams": True, "description": "JSON object: field name to JSON schema"})
    inputs.append({"label": "Max Output Length", "name": f"{pre}MaxOutputLength", "type": "number", "default": 2000, "optional": True, "additionalParams": True})
    return (pre, f"Requests {verb}", f"Execute HTTP {verb.upper()} requests", inputs)


def rebrand(v):
    """The product name of the original never appears in the distributed UI (R6)."""
    if isinstance(v, str):
        return v.replace("Flowise", "VibeFlow").replace("flowise-callback", "vibeflow-callback")
    if isinstance(v, list):
        return [rebrand(x) for x in v]
    if isinstance(v, dict):
        return {k: rebrand(x) for k, x in v.items()}
    return v


def main():
    annex = {n["name"]: n for n in json.loads(ANNEX.read_text(encoding="utf-8"))}
    tpl = {}
    for f in sorted(glob.glob(str(ROOT / "assets" / "marketplaces" / "agentflowsv2" / "*.json"))):
        for n in json.loads(pathlib.Path(f).read_text(encoding="utf-8"))["nodes"]:
            d = n["data"]
            cur = tpl.get(d["name"])
            if cur is None or (float(d.get("version", 0)), len(d.get("inputParams", []))) > (float(cur.get("version", 0)), len(cur.get("inputParams", []))):
                tpl[d["name"]] = d

    nodes = []
    for name, color in AGENTFLOW_COLORS.items():
        a = annex[name]
        t = tpl.get(name, {})
        params = [clean_param(p) for p in t.get("inputParams", [])] if t else list(EXECUTE_FLOW_INPUTS)
        params = patch_agentflow(name, params)
        desc = {
            "label": a["label"], "name": name, "version": float(a["version"]), "type": a["type"], "icon": "",
            "category": "Agent Flows", "description": a["description"], "baseClasses": [a["type"]], "color": color,
            "inputs": params,
        }
        if name == "agentAgentflow":
            params = [p for p in params if p["name"] not in AGENT_HIDDEN]
            at = next(i for i, p in enumerate(params) if p["name"] == "agentTools") + 1
            desc["inputs"] = params[:at] + [AGENT_MCP, AGENT_SKILLS] + params[at:]
        if name == "httpAgentflow":
            # The OAuth2 credentials are sent as a bearer token.
            for p in params:
                if p["type"] == "credential":
                    p["credentialNames"] = p["credentialNames"] + OAUTH2
        if name == "startAgentflow":
            desc["hideInput"] = True
        if name in ("loopAgentflow",):
            desc["hideOutput"] = True
        if name == "stickyNoteAgentflow":
            desc["hideInput"] = True
            desc["hideOutput"] = True
        nodes.append(desc)

    for name in CHAT_MODELS + EMBEDDINGS:
        a = annex[name]
        cat = "Chat Models" if name in CHAT_MODELS else "Embeddings"
        base = ["BaseChatModel", "BaseLanguageModel", "Runnable"] if cat == "Chat Models" else ["Embeddings"]
        d = {
            "label": a["label"], "name": name, "version": float(a["version"]), "type": a["type"], "icon": "",
            "category": cat, "description": a["description"], "baseClasses": [a["type"]] + base, "inputs": model_inputs(a),
        }
        nodes.append(d)

    nodes.append({
        "label": "VibeFlow Mock Chat (tests)", "name": "vibeflowMockChat", "version": 1.0, "type": "VibeflowMockChat", "icon": "",
        "category": "Chat Models", "description": "Deterministic offline model for tests and demos: echoes the user message, calls a tool when asked with 'use tool <name>'.",
        "baseClasses": ["VibeflowMockChat", "BaseChatModel", "BaseLanguageModel", "Runnable"],
        "inputs": [
            {"label": "Fixed Reply", "name": "mockReply", "type": "string", "optional": True, "description": "When set, the model always answers this text"},
            {"label": "Delay (ms)", "name": "mockDelayMs", "type": "number", "optional": True, "additionalParams": True},
            {"label": "Streaming", "name": "streaming", "type": "boolean", "default": True, "optional": True, "additionalParams": True},
        ],
    })

    nodes.append({
        "label": "VibeFlow Mock Embeddings (tests)", "name": "vibeflowMockEmbeddings", "version": 1.0, "type": "VibeflowMockEmbeddings", "icon": "",
        "category": "Embeddings", "description": "Deterministic offline vectors for the tests. Hidden in the interface.",
        "baseClasses": ["VibeflowMockEmbeddings", "Embeddings"], "inputs": [],
    })

    for name, label, description, inputs in NATIVE_TOOLS + [request_tool(v) for v in ("Get", "Post", "Put", "Delete")]:
        nodes.append({"label": label, "name": name, "version": 1.0, "type": label.replace(" ", ""), "icon": "", "category": "Tools",
                      "description": description, "baseClasses": [label.replace(" ", ""), "Tool"], "inputs": inputs})
    for name, label, inputs in SERVICE_TOOLS:
        a = annex[name]
        nodes.append({"label": label, "name": name, "version": float(a["version"]), "type": a["type"], "icon": "", "category": "Tools",
                      # Google Docs has no action that deletes.
                      "description": a["description"].replace("updating, and deleting documents", "and updating documents"), "baseClasses": [a["type"], "Tool"], "inputs": inputs})
    nodes.append({
        "label": "Agentflow Tool", "name": "ChatflowTool", "version": 1.0, "type": "ChatflowTool", "icon": "", "category": "Tools",
        "description": "Let the agent call another agentflow", "baseClasses": ["ChatflowTool", "Tool"],
        "inputs": [
            {"label": "Select Agentflow", "name": "selectedChatflow", "type": "asyncOptions", "loadMethod": "listFlows"},
            {"label": "Tool Name", "name": "name", "type": "string", "placeholder": "research_assistant"},
            {"label": "Tool Description", "name": "description", "type": "string", "rows": 3, "description": "Tells the agent when to call this flow"},
        ],
    })

    for name, label, description, inputs in MCP_SERVERS:
        nodes.append({"label": label, "name": name, "version": 1.0, "type": label + " Tool", "icon": "", "category": "MCP Servers",
                      "description": description, "baseClasses": ["Tool"], "inputs": [*inputs, MCP_ACTIONS]})

    for name, label, category, description, inputs in DOCUMENTS:
        nodes.append({"label": label, "name": name, "version": 1.0, "type": label, "icon": "", "category": category,
                      "description": description, "baseClasses": [label], "inputs": inputs})

    creds = []
    for c in json.loads((ANNEX.parent / "credentials.json").read_text(encoding="utf-8")) + EXTRA_CREDENTIALS:
        fields = [{"label": i[0], "name": i[1], "type": "string" if i[2] == "options" else i[2]} for i in c["inputs"] or []]
        details = CREDENTIALS.get(c["name"], {})
        fields = details.get("inputs", fields)
        creds.append({"label": c["label"], "name": c["name"], "version": float(c["version"]), "description": details.get("description", ""), "inputs": fields})
    cred_out = OUT.parent / "credentials.json"
    cred_out.write_text(json.dumps({"credentials": rebrand(sorted(creds, key=lambda c: c["label"].lower()))}, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"{len(creds)} credential descriptors written to {cred_out.relative_to(ROOT)}")

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps({"nodes": rebrand(nodes)}, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"{len(nodes)} node descriptors written to {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
