const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    apiKey: {
        type: OptionType.STRING,
        description: "API Key.",
        default: "",
    },
    model: {
        type: OptionType.STRING,
        description: "AI Model to use.",
        default: "google/gemini-3-flash-preview",
    },
    systemPrompt: {
        type: OptionType.STRING,
        description: "System Prompt for the AI. Placeholders: {current_user}, {current_time}",
        default: "You are a helpful assistant who answers questions for the user in a concise and short way while using the least amount of words and punctuation.\nCurrent user: {current_user}\nCurrent time: {current_time}",
    },
    maxTokens: {
        type: OptionType.NUMBER,
        description: "Maximum number of tokens in the response.",
        default: 500,
    },
    endpoint: {
        type: OptionType.STRING,
        description: "OpenAI Compatible AI Endpoint.",
        default: "https://openrouter.ai/api/v1/chat/completions",
    },
    endpointPermission: {
        type: OptionType.COMPONENT,
        description: "AI endpoint permission notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                color: "info",
                text: `TriviaAI sends prompts to ${settings.store.endpoint || "https://openrouter.ai/api/v1/chat/completions"}.`,
            };
        },
    },
    context: {
        type: OptionType.NUMBER,
        description: "Number of previous messages to include as context.",
        default: 0,
    },
    passMessageAuthorName: {
        type: OptionType.BOOLEAN,
        description: "Prepend the author's name to the message content when passing it to the AI. This can help the AI distinguish between different users in a conversation.",
        default: true,
    },
    treatSelfAsAssistant: {
        type: OptionType.BOOLEAN,
        description: "When enabled, your own messages will be treated as assistant messages in the context. This causes some models to start generating fanfic.",
        default: false,
    },
    mode: {
        type: OptionType.SELECT,
        description: "How should answers be handled?",
        options: [
            { label: "Auto Reply", value: "autoreply" },
            { label: "Replace Chatbar Text", value: "chatbar", default: true },
            { label: "Clyde", value: "bot" },
        ],
    },
    supportImages: {
        type: OptionType.BOOLEAN,
        description: "Pass images to the AI for context (if any). This is not supported by all models.",
        default: true,
    },
    sendImagesAsBase64: {
        type: OptionType.BOOLEAN,
        description: "Send images to the AI as base64.",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

async function queryAi(channelId: string, prompt: string): Promise<void> {
    const apiKey = (settings.store.apiKey || "").trim();
    const endpoint = (settings.store.endpoint || "https://openrouter.ai/api/v1/chat/completions").trim();
    if (!apiKey) {
        messages.sendBotMessage(channelId, "TriviaAI: set an API key in plugin settings first.");
        return;
    }
    const me = stores.me();
    const sys = (settings.store.systemPrompt || "")
        .replaceAll("{current_user}", me?.username || "User")
        .replaceAll("{current_time}", new Date().toISOString());

    const res = await fetch(endpoint, {
        method: "POST",
        headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${apiKey}`,
        },
        body: JSON.stringify({
            model: settings.store.model || "google/gemini-3-flash-preview",
            max_tokens: Number(settings.store.maxTokens) || 500,
            messages: [
                { role: "system", content: sys },
                { role: "user", content: prompt },
            ],
        }),
    });
    if (!res.ok) {
        messages.sendBotMessage(channelId, `TriviaAI: endpoint returned HTTP ${res.status}.`);
        return;
    }
    const data = await res.json<any>();
    const answer = String(data?.choices?.[0]?.message?.content ?? "").trim();
    if (!answer) {
        messages.sendBotMessage(channelId, "TriviaAI: empty answer from model.");
        return;
    }
    if (settings.store.mode === "autoreply") {
        await RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: answer } });
    } else {
        native.copyToClipboard?.(answer);
        messages.sendBotMessage(channelId, `TriviaAI: ${answer}`);
    }
}

function handleTriviaClick(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId || "";
    const msg = channelId && event.messageId
        ? stores.message(channelId, event.messageId)
        : undefined;
    const rawContent = String(msg?.content || "").trim() || (native.readClipboard?.() || "").trim();
    if (!channelId || !rawContent) {
        native.showToast?.("TriviaAI: no message text found to answer.", "warning");
        return;
    }
    if (!(settings.store.apiKey || "").trim()) {
        native.showToast?.("TriviaAI: set an API key in plugin settings first.", "warning");
        return;
    }
    const ctxCount = Math.max(0, Number(settings.store.context) || 0);
    let prompt = rawContent;
    if (ctxCount > 0) {
        const recent = stores.messages(channelId, ctxCount + 1);
        const lines = recent
            .filter(m => String(m?.content || "").trim().length > 0)
            .map(m => {
                const name = m?.author?.global_name || m?.author?.username || "User";
                return settings.store.passMessageAuthorName ? `${name}: ${m.content}` : String(m.content);
            });
        if (lines.length) {
            prompt = `${lines.join("\n")}\n\nQuestion: ${rawContent}`;
        }
    } else if (settings.store.passMessageAuthorName && msg?.author) {
        const name = msg.author.global_name || msg.author.username || "User";
        prompt = `${name}: ${rawContent}`;
    }
    native.showToast?.("TriviaAI: querying AI model…", "info");
    void queryAi(channelId, prompt).catch(() => {
        native.showToast?.("TriviaAI: request failed.", "danger");
    });
}

definePlugin({
    name: "TriviaAI",
    description: "A plugin that helps you answer trivia questions using AI.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [{ name: "yash", id: "889150838658977874" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-trivia-ai", label: "Answer with TriviaAI", onClick: handleTriviaClick }),
            ui.messagePopover.add("trivia-ai", { label: "TriviaAI", onClick: handleTriviaClick }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "trivia",
            description: "Ask the configured TriviaAI endpoint a question",
            usage: "/trivia <question>",
            execute(ctx) {
                const prompt = ctx.rawArgs.trim();
                if (!prompt) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /trivia <question>");
                    return { cancel: true };
                }
                void queryAi(ctx.channelId, prompt).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "TriviaAI: request failed.");
                });
                return { cancel: true };
            },
        },
    ],
});
