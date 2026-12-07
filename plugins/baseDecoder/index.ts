const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    clickMethod: {
        description: "Change the button to decode base64 content of any message.",
        type: OptionType.SELECT,
        options: [
            { label: "Left Click to decode the base64 content.", value: "Left", default: true },
            { label: "Right click to decode the base64 content.", value: "Right" },
        ],
    },
});

const B64_RE = /\b(?:[A-Za-z0-9+/]{4}){2,}(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?\b/g;

function decodeBase64Matches(text: string): string[] {
    const out: string[] = [];
    const matches = text.match(B64_RE) ?? [];
    for (const token of matches) {
        try {
            const decoded = atob(token);
            // Keep printable UTF-8 / ASCII text
            if (decoded.length >= 2 && /^[\x20-\x7e\r\n\t]+$/.test(decoded)) {
                out.push(decoded);
            }
        } catch {
            // Not valid base64
        }
    }
    return out;
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "DecodeBase64",
    description: "Decode base64 content of any message and copy the decoded content.",
    tags: ["Appearance", "Customisation", "Chat"],
    authors: [{ name: "ThePirateStoner", id: "1196220620376121381" }],
    settings,

    start() {
        removePopover = ui.messagePopover.add("decode-base64", {
            label: "Decode B64",
            clickMethod: settings.store.clickMethod,
            onClick(event) {
                const msg = (event.channelId && event.messageId && stores.message(event.channelId, event.messageId))
                    || (event.channelId && stores.messages(event.channelId, 1)[0])
                    || undefined;
                const decoded = typeof msg?.content === "string" ? decodeBase64Matches(msg.content) : [];
                if (decoded.length === 0) {
                    native.showToast?.("DecodeBase64: no base64 text found in message", "info");
                    return;
                }
                const joined = decoded.join("\n");
                native.copyToClipboard?.(joined);
                ui.modals.alert("Decoded Base64 (Copied)", joined);
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "decodeb64",
            description: "Decode base64 text or a cached message's base64 payload and copy it",
            usage: "/decodeb64 <base64|messageId>",
            execute(ctx) {
                const input = ctx.rawArgs.trim();
                if (!input) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decodeb64 <base64|messageId>");
                    return { cancel: true };
                }
                const cached = /^\d{17,20}$/.test(input) ? stores.message(ctx.channelId, input) : undefined;
                const source = typeof cached?.content === "string" ? cached.content : input;
                const decoded = decodeBase64Matches(source);
                if (decoded.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "No valid Base64 content found.");
                    return { cancel: true };
                }
                const joined = decoded.join("\n");
                native.copyToClipboard?.(joined);
                messages.sendBotMessage(ctx.channelId, `Decoded Base64 (copied): ${joined}`);
                return { cancel: true };
            },
        },
    ],
});
