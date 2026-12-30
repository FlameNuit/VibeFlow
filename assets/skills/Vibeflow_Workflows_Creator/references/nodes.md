# Agent Flows nodes

Generated from the catalogue. Dynamic lists (models, tools, flows) are filled in by VibeFlow.

## Start — `startAgentflow`

Starting point of the agentflow

- `startInputType` (options), required, values: `chatInput`, `formInput`, `webhookTrigger`, `scheduleInput`, default `chatInput`: Input Type
- `formTitle` (string), required: Form Title
- `formDescription` (string), required: Form Description
- `formInputTypes` (array), required: Form Input Types. Specify the type of form input
  - `type` (options), required, values: `string`, `number`, `boolean`, `options`, default `string`: Type
  - `label` (string), required: Label
  - `name` (string), required: Variable Name. Variable name must be camel case. For example: firstName, lastName, etc.
  - `addOptions` (array), required: Add Options
    - `option` (string), required: Option
- `webhookMethod` (options), required, values: `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, default `POST`: HTTP Method
- `webhookContentType` (options), values: `application/json`, `application/x-www-form-urlencoded`, default `application/json`: Content Type. Expected Content-Type of incoming requests. For application/x-www-form-urlencoded, if the entire payload is a JSON string in a "payload" field (e.g. GitHub webhooks), it is automatically parsed — use 
- `webhookURL` (string): Webhook URL. Send a request to this URL to trigger the workflow
- `webhookInputMode` (options), required, values: `text`, `none`, `payload`, default `text`: Input Mode. What this Start node passes as input to the rest of the flow when a webhook fires.
- `webhookDefaultInput` (string): Custom Text. Text passed to downstream nodes as the user input. Use {{ $webhook.body.* }}, {{ $webhook.headers.* }}, or {{ $webhook.query.* }} to interpolate fields from the incoming request.
- `webhookEnableAuth` (boolean), default `False`: Verify request signature. Reject incoming requests that do not include a valid signature. Turn this on if your sender (GitHub, Stripe, Slack, GitLab, etc.) signs each request with a shared secret, then generate a secret below 
- `webhookSecret` (string): Webhook Secret. Click Generate Secret to create a random shared secret, then copy it into your sender so it can sign each request. Use Signature Header and Signature Type below to match how your sender delivers the s
- `webhookSignatureHeader` (string): Signature Header. The request header that carries the signature. e.g. x-hub-signature-256 for GitHub, stripe-signature for Stripe, x-gitlab-token for GitLab.
- `webhookSignatureType` (options), values: `hmac-sha256`, `plain-token`, default `hmac-sha256`: Signature Type. How to verify the signature. HMAC-SHA256 for GitHub, Stripe, Slack (supports sha256=<hex> prefix automatically). Plain Token for GitLab-style plain secret comparison.
- `webhookResponseMode` (options), required, values: `sync`, `async`, `stream`, default `sync`: Response Mode. How VibeFlow replies to the incoming webhook request.
- `callbackUrl` (string): Callback URL. Optional. VibeFlow will POST the flow result to this URL when the flow finishes. Leave blank for fire-and-forget — the flow still runs in the background, but no callback is delivered.
- `callbackSecret` (string): Callback Secret. Optional. If set, outgoing callback POSTs are signed with HMAC-SHA256 and delivered as X-VibeFlow-Signature: sha256=<hex> so your callback endpoint can verify the request came from VibeFlow.
- `webhookEnableValidation` (boolean), default `False`: Validate request shape. Reject requests that are missing required headers, body fields, or query parameters declared below. Turn this on to enforce a request contract and catch bad requests early. Leave off to accept any pay
- `webhookQueryParams` (array): Expected Query Parameters. Declare expected query parameters. Leave empty to accept any.
  - `name` (string), required: Variable Name
  - `required` (boolean), required: Required
- `webhookBodyParams` (array): Expected Body Parameters. Define expected parameters in the webhook request body. Leave empty to accept any JSON body.
  - `name` (string), required: Variable Name
  - `type` (options), required, values: `string`, `number`, `boolean`, `object`, `array[string]`, `array[number]`, `array[boolean]`, `array[object]`, default `string`: Type
  - `required` (boolean), required: Required
- `webhookHeaderParams` (array): Expected Headers. Declare expected request headers. Leave empty to accept any.
  - `name` (string), required: Header Name
  - `required` (boolean), required: Required
- `scheduleType` (options), required, values: `visualPicker`, `cronExpression`, default `visualPicker`: Schedule Type
- `scheduleCronExpression` (string), required: Cron Expression. Standard 5-field cron expression (minute hour day month weekday). Example: "0 9 * * 1-5" runs at 09:00 every weekday.
- `scheduleFrequency` (options), required, values: `hourly`, `daily`, `weekly`, `monthly`: Frequency
- `scheduleOnMinute` (number), required: On Minute. Minute of the hour when the schedule should run (0-59). For example, "30" means the schedule will run at the 30th minute of the hour.
- `scheduleOnTime` (timePicker), required: On Time
- `scheduleOnDayOfWeek` (weekDaysPicker), required: On Day of Week
- `scheduleOnDayOfMonth` (monthDaysPicker), required: On Day of Month
- `scheduleEndDate` (datePicker): End Date. Optional date after which the schedule will stop firing.
- `scheduleTimezone` (options), default `UTC`: Timezone. IANA timezone. Defaults to UTC.
- `scheduleInputMode` (options), required, values: `text`, `form`, `none`, default `text`: Schedule Input Mode. How the schedule should invoke this flow on each fire.
- `scheduleDefaultInput` (string), required: Default Input. Default question/input passed to the flow when it is triggered by the scheduler.
- `scheduleFormInputTypes` (array), required: Form Fields. Define the typed fields this scheduled flow receives on each fire.
  - `type` (options), required, values: `string`, `number`, `boolean`, `options`, default `string`: Type
  - `label` (string), required: Label
  - `name` (string), required: Variable Name. Variable name must be camel case. For example: firstName, lastName, etc.
  - `addOptions` (array), required: Add Options
    - `option` (string), required: Option
- `scheduleFormDefaults` (json): Default Form Values. Default values for the form fields above, as a JSON object keyed by variable name. Example: { "team": "engineering", "metric": "p95" }
- `startEphemeralMemory` (boolean): Ephemeral Memory. Start fresh for every execution without past chat history
- `startState` (array): Flow State. Runtime state during the execution of the workflow
  - `key` (string), required: Key
  - `value` (string): Value
- `startPersistState` (boolean): Persist State. Persist the state in the same session

## LLM — `llmAgentflow`

Large language models to analyze user-provided inputs and generate responses

- `llmModel` (asyncOptions), required: Model
- `llmMessages` (array): Messages
  - `role` (options), required, values: `system`, `assistant`, `developer`, `user`: Role
  - `content` (string), required: Content
- `llmEnableMemory` (boolean), default `True`: Enable Memory. Enable memory for the conversation thread
- `llmMemoryType` (options), values: `allMessages`, `windowSize`, `conversationSummary`, `conversationSummaryBuffer`, default `allMessages`: Memory Type
- `llmMemoryWindowSize` (number), required, default `20`: Window Size. Uses a fixed window size to surface the last N messages
- `llmMemoryMaxTokenLimit` (number), required, default `2000`: Max Token Limit. Summarize conversations once token limit is reached. Default to 2000
- `llmUserMessage` (string): Input Message. Add an input message as user message at the end of the conversation
- `llmReturnResponseAs` (options), required, values: `userMessage`, `assistantMessage`, default `userMessage`: Return Response As
- `llmStructuredOutput` (array): JSON Structured Output. Instruct the LLM to give output in a JSON structured schema
  - `key` (string), required: Key
  - `type` (options), required, values: `string`, `stringArray`, `number`, `boolean`, `enum`, `jsonArray`: Type
  - `enumValues` (string): Enum Values. Enum values. Separated by comma
  - `jsonSchema` (code): JSON Schema. JSON schema for the structured output
  - `description` (string), required: Description
- `llmUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Agent — `agentAgentflow`

Dynamically choose and utilize tools during runtime, enabling multi-step reasoning

- `agentModel` (asyncOptions), required: Model
- `agentMessages` (array): Messages
  - `role` (options), required, values: `system`, `assistant`, `developer`, `user`: Role
  - `content` (string), required: Content
- `agentToolsBuiltInOpenAI` (multiOptions), values: `web_search_preview`, `code_interpreter`, `image_generation`: OpenAI Built-in Tools
- `agentTools` (array): Tools
  - `agentSelectedTool` (asyncOptions), required: Tool
  - `agentSelectedToolRequiresHumanInput` (boolean): Require Human Input
- `agentMcpServers` (array): MCP Servers. Servers of the Model Context Protocol. Every chosen action becomes a tool of the agent.
  - `agentSelectedMcpServer` (asyncOptions), required: Server
  - `agentSelectedMcpRequiresHumanInput` (boolean): Require Human Input
- `agentSkills` (array): Skills. Skills the agent can load on demand. Skills with scripts need the Bash tool.
  - `skill` (asyncOptions), required: Skill
- `agentKnowledgeDocumentStores` (array): Knowledge (Document Stores). Give your agent context about different document sources. Document stores must be upserted in advance.
  - `documentStore` (asyncOptions), required: Document Store
  - `docStoreDescription` (string), required: Describe Knowledge
  - `returnSourceDocuments` (boolean): Return Source Documents
- `agentEnableMemory` (boolean), default `True`: Enable Memory. Enable memory for the conversation thread
- `agentMemoryType` (options), values: `allMessages`, `windowSize`, `conversationSummary`, `conversationSummaryBuffer`, default `allMessages`: Memory Type
- `agentMemoryWindowSize` (number), required, default `20`: Window Size. Uses a fixed window size to surface the last N messages
- `agentMemoryMaxTokenLimit` (number), required, default `2000`: Max Token Limit. Summarize conversations once token limit is reached. Default to 2000
- `agentUserMessage` (string): Input Message. Add an input message as user message at the end of the conversation
- `agentReturnResponseAs` (options), required, values: `userMessage`, `assistantMessage`, default `userMessage`: Return Response As
- `agentStructuredOutput` (array): JSON Structured Output. Instruct the Agent to give output in a JSON structured schema
  - `key` (string), required: Key
  - `type` (options), required, values: `string`, `stringArray`, `number`, `boolean`, `enum`, `jsonArray`: Type
  - `enumValues` (string): Enum Values. Enum values. Separated by comma
  - `jsonSchema` (code): JSON Schema. JSON schema for the structured output
  - `description` (string), required: Description
- `agentUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Condition — `conditionAgentflow`

Split flows based on If Else conditions

- `conditions` (array), required: Conditions. Values to compare
  - `type` (options), required, values: `string`, `number`, `boolean`, default `string`: Type
  - `value1` (string), required: Value 1. First value to be compared with
  - `operation` (options), required, values: `contains`, `endsWith`, `equal`, `notContains`, `notEqual`, `regex`, `startsWith`, `isEmpty`, `notEmpty`, default `equal`: Operation. Type of operation
  - `value2` (string), required: Value 2. Second value to be compared with
  - `value1` (number), required: Value 1. First value to be compared with
  - `operation` (options), required, values: `smaller`, `smallerEqual`, `equal`, `notEqual`, `larger`, `largerEqual`, `isEmpty`, `notEmpty`, default `equal`: Operation. Type of operation
  - `value2` (number), required, default `0`: Value 2. Second value to be compared with
  - `value1` (boolean), required, default `False`: Value 1. First value to be compared with
  - `operation` (options), required, values: `equal`, `notEqual`, default `equal`: Operation. Type of operation
  - `value2` (boolean), required, default `False`: Value 2. Second value to be compared with

## Condition Agent — `conditionAgentAgentflow`

Utilize an agent to split flows based on dynamic conditions

- `conditionAgentModel` (asyncOptions), required: Model
- `conditionAgentInstructions` (string), required: Instructions. A general instructions of what the condition agent should do
- `conditionAgentInput` (string), required: Input. Input to be used for the condition agent
- `conditionAgentScenarios` (array), required: Scenarios. Define the scenarios that will be used as the conditions to split the flow
  - `scenario` (string), required: Scenario
- `conditionAgentEnableMemory` (boolean), default `True`: Enable Memory. Enable memory for the conversation thread
- `conditionAgentMemoryType` (options), values: `allMessages`, `windowSize`, `conversationSummary`, `conversationSummaryBuffer`, default `allMessages`: Memory Type
- `conditionAgentMemoryWindowSize` (number), required, default `20`: Window Size. Uses a fixed window size to surface the last N messages
- `conditionAgentMemoryMaxTokenLimit` (number), required, default `2000`: Max Token Limit. Summarize conversations once token limit is reached. Default to 2000
- `conditionAgentOverrideSystemPrompt` (boolean): Override System Prompt. Override initial system prompt for Condition Agent
- `conditionAgentSystemPrompt` (string): Node System Prompt. Expert use only. Modifying this can significantly alter agent behavior. Leave default if unsure

## Human Input — `humanInputAgentflow`

Request human input, approval or rejection during execution

- `humanInputDescriptionType` (options), required, values: `fixed`, `dynamic`: Description Type
- `humanInputDescription` (string), required: Description
- `humanInputModel` (asyncOptions), required: Model
- `humanInputModelPrompt` (string), required: Prompt
- `humanInputEnableFeedback` (boolean), required, default `True`: Enable Feedback

## Loop — `loopAgentflow`

Loop back to a previous node

- `loopBackToNode` (asyncOptions), required: Loop Back To
- `maxLoopCount` (number), required, default `5`: Max Loop Count
- `fallbackMessage` (string): Fallback Message. Message to display if the loop count is exceeded
- `loopUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Iteration — `iterationAgentflow`

Execute the nodes within the iteration block through N iterations

- `iterationInput` (string), required: Array Input. The input array to iterate over

## Direct Reply — `directReplyAgentflow`

Directly reply to the user with a message

- `directReplyMessage` (string), required: Message

## Custom Function — `customFunctionAgentflow`

Execute custom function

- `customFunctionInputVariables` (array): Input Variables. Input variables can be used in the function with prefix $. For example: $foo
  - `variableName` (string), required: Variable Name
  - `variableValue` (string), required: Variable Value
- `customFunctionJavascriptFunction` (code), required: Javascript Function. The function to execute. Must return a string or an object that can be converted to a string.
- `customFunctionUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Tool — `toolAgentflow`

Tools allow LLM to interact with external systems

- `toolAgentflowSelectedTool` (asyncOptions), required: Tool
- `toolInputArgs` (array), required: Tool Input Arguments
  - `inputArgName` (asyncOptions), required: Input Argument Name
  - `inputArgValue` (string), required: Input Argument Value
- `toolUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Retriever — `retrieverAgentflow`

Retrieve information from vector database

- `retrieverKnowledgeDocumentStores` (array), required: Knowledge (Document Stores). Document stores to retrieve information from. Document stores must be upserted in advance.
  - `documentStore` (asyncOptions), required: Document Store
- `retrieverQuery` (string), required: Retriever Query
- `outputFormat` (options), required, values: `text`, `textWithMetadata`, default `text`: Output Format
- `retrieverUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## HTTP — `httpAgentflow`

Send a HTTP request

- `credential` (credential): HTTP Credential
- `method` (options), required, values: `GET`, `POST`, `PUT`, `DELETE`, `PATCH`, default `GET`: Method
- `url` (string), required: URL
- `headers` (array): Headers
  - `key` (string), required: Key
  - `value` (string), required: Value
- `queryParams` (array): Query Params
  - `key` (string), required: Key
  - `value` (string), required: Value
- `bodyType` (options), values: `json`, `raw`, `formData`, `xWwwFormUrlencoded`: Body Type
- `body` (string): Body
- `body` (array): Body
  - `key` (string), required: Key
  - `value` (string), required: Value
- `responseType` (options), values: `json`, `text`, `arraybuffer`, `base64`: Response Type

## Execute Flow — `executeFlowAgentflow`

Execute another flow

- `credential` (credential): Connect Credential
- `executeFlowSelectedFlow` (asyncOptions), required: Select Flow
- `executeFlowInput` (string), required: Input
- `executeFlowOverrideConfig` (json): Override Config. Override the config passed to the flow
- `executeFlowBaseURL` (string): Base URL. Base URL of the server. Defaults to the URL of this instance
- `executeFlowReturnResponseAs` (options), required, values: `userMessage`, `assistantMessage`, default `userMessage`: Return Response As
- `executeFlowUpdateState` (array): Update Flow State. Update runtime state during the execution of the workflow
  - `key` (asyncOptions), required: Key
  - `value` (string), required: Value

## Sticky Note — `stickyNoteAgentflow`

Add notes to the agent flow

- `note` (string): 

## Chat Models (names accepted by the model or tool inputs)

- `chatOpenAI`: OpenAI. Wrapper around OpenAI large language models that use the Chat endpoint
- `chatOpenAICustom`: OpenAI Custom Model. Custom/FineTuned model using OpenAI Chat compatible API
- `azureChatOpenAI`: Azure OpenAI. Wrapper around Azure OpenAI large language models that use the Chat endpoint
- `chatOllama`: Ollama. Chat completion using open-source LLM on Ollama
- `chatAnthropic`: Anthropic Claude. Wrapper around ChatAnthropic large language models that use the Chat endpoint
- `chatGoogleGenerativeAI`: Google Gemini. Wrapper around Google Gemini large language models that use the Chat endpoint
- `chatOpenRouter`: OpenRouter. Wrapper around Open Router Inference API
- `chatDeepseek`: Deepseek. Wrapper around Deepseek large language models that use the Chat endpoint
- `groqChat`: Groq. Wrapper around Groq API with LPU Inference Engine
- `chatMistralAI`: MistralAI. Wrapper around Mistral large language models that use the Chat endpoint
- `chatTogetherAI`: TogetherAI. Wrapper around TogetherAI large language models
- `chatFireworks`: Fireworks AI. Wrapper around Fireworks Chat Endpoints
- `chatXAI`: xAI Grok. Wrapper around Grok from XAI
- `chatCerebras`: Cerebras. Wrapper around Cerebras Inference API
- `chatSambanova`: SambaNova. Wrapper around Sambanova Chat Endpoints
- `chatNvidiaNIM`: Nvidia NIM. Wrapper around NVIDIA NIM Inference API
- `chatLitellm`: LiteLLM. Connect to a Litellm server using OpenAI-compatible API
- `chatLocalAI`: LocalAI. Use local LLMs like llama.cpp, gpt4all using LocalAI
- `chatPerplexity`: Perplexity. Wrapper around Perplexity large language models that use the Chat endpoint
- `chatCometAPI`: Comet. Wrapper around CometAPI large language models that use the Chat endpoint
- `chatAlibabaTongyi`: Alibaba Tongyi. Wrapper around Alibaba Tongyi Chat Endpoints
- `chatCohere`: Cohere. Wrapper around Cohere Chat Endpoints
- `chatHuggingFace`: HuggingFace. Wrapper around HuggingFace large language models
- `chatCloudflareWorkersAI`: Cloudflare Workers AI. Wrapper around Cloudflare Workers AI chat models
- `chatBaiduWenxin`: Baidu Wenxin. Wrapper around BaiduWenxin Chat Endpoints
- `chatNemoGuardrails`: Nemo Guardrails. Access models through the Nemo Guardrails API
- `chatIBMWatsonx`: IBM Watsonx. Wrapper around IBM watsonx.ai foundation models
- `chatGoogleVertexAI`: Google VertexAI. Wrapper around VertexAI large language models that use the Chat endpoint
- `awsChatBedrock`: AWS Bedrock. Wrapper around AWS Bedrock large language models. Supports built-in, imported, fine-tuned, and provisioned-throughput models.

## Tools (names accepted by the model or tool inputs)

- `readTool`: Read. Read files, folders and glob patterns
- `writeTool`: Write. Create files and folders inside the workspace
- `editTool`: Edit. Modify or rename files inside the workspace and return a diff
- `deleteTool`: Delete. Permanently delete files or folders inside the workspace
- `lsTool`: Ls. List folders
- `grepTool`: Grep. Search text with regular expressions
- `bashTool`: Bash. Run any shell command on the host
- `gitTool`: Git. Run allow-listed git commands (no push, pull, merge or config)
- `calculator`: Calculator. Perform calculations on response
- `currentDateTime`: CurrentDateTime. Get todays day, date and time.
- `requestsGet`: Requests Get. Execute HTTP GET requests
- `requestsPost`: Requests Post. Execute HTTP POST requests
- `requestsPut`: Requests Put. Execute HTTP PUT requests
- `requestsDelete`: Requests Delete. Execute HTTP DELETE requests
- `openAPIToolkit`: OpenAPI Toolkit. Load OpenAPI specification, and converts each API endpoint to a tool
- `webBrowser`: Web Browser. Gives agent the ability to visit a website and extract information
- `codeInterpreterE2B`: Code Interpreter by E2B. Execute code in a sandbox environment
- `awsDynamoDBKVStorage`: AWS DynamoDB KV Storage. Store and retrieve versioned text values in AWS DynamoDB
- `awsSNS`: AWS SNS. Publish messages to AWS SNS topics
- `composio`: Composio. Toolset with over 250+ Apps for building AI-powered applications
- `gmail`: Gmail. Perform Gmail operations for drafts, messages, labels, and threads
- `microsoftOutlook`: Microsoft Outlook. Perform Microsoft Outlook operations for calendars, events, and messages
- `microsoftTeams`: Microsoft Teams. Perform Microsoft Teams operations for channels, chats, and chat messages
- `googleCalendarTool`: Google Calendar. Perform Google Calendar operations such as managing events, calendars, and checking availability
- `googleDriveTool`: Google Drive. Perform Google Drive operations such as managing files, folders, sharing, and searching
- `googleDocsTool`: Google Docs. Perform Google Docs operations such as creating, reading, and updating documents, as well as text manipulation
- `googleSheetsTool`: Google Sheets. Perform Google Sheets operations such as managing spreadsheets, reading and writing values
- `jiraTool`: Jira. Perform Jira operations for issues, comments, and users
- `stripeAgentTool`: StripeAgentTool. Use Stripe Agent function calling for financial transactions
- `tavilyAPI`: Tavily API. Wrapper around TavilyAPI - A specialized search engine designed for LLMs and AI agents
- `braveSearchAPI`: BraveSearch API. Wrapper around BraveSearch API - a real-time API to access Brave search results
- `serper`: Serper. Wrapper around Serper.dev - Google Search API
- `serpAPI`: Serp API. Wrapper around SerpAPI - a real-time API to access Google search results
- `searchAPI`: SearchApi. Real-time API for accessing Google Search data
- `exaSearch`: Exa Search. Wrapper around Exa Search API - search engine fully designed for use by LLMs
- `googleCustomSearch`: Google Custom Search. Wrapper around Google Custom Search API - a real-time API to access Google search results
- `searXNG`: SearXNG. Wrapper around SearXNG - a free internet metasearch engine
- `wolframAlpha`: WolframAlpha. Wrapper around WolframAlpha - a powerful computational knowledge engine
- `arxiv`: Arxiv. Search and read content from academic papers on Arxiv
- `webScraperTool`: Web Scraper Tool. Scrapes web pages recursively by following links OR by fetching URLs from the default sitemap.
- `jsonPathExtractor`: JSON Path Extractor. Extract values from JSON using path expressions
- `ChatflowTool`: Agentflow Tool. Let the agent call another agentflow
