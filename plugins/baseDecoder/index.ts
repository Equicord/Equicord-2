import { getContextMessage } from "../viewRaw/messageContext";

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

const B64_RE = /(?<![A-Za-z0-9+/])(?:[A-Za-z0-9+/]{4})+(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?(?![A-Za-z0-9+/=])|(?<![A-Za-z0-9+/])[A-Za-z0-9+/]{2,3}={1,2}(?![A-Za-z0-9+/=])/g;

function decodeBase64Matches(text: string): string[] {
    const out: string[] = [];
    const matches = text.match(B64_RE) ?? [];
    for (const token of matches) {
        try {
            const bytes = Uint8Array.from(atob(token), character => character.charCodeAt(0));
            const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
            if (decoded && !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(decoded)) {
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
            icon: "icons/AngleBrackets.svg",
            tooltip: "Decode Base64",
            label: "Decode B64",
            clickMethod: settings.store.clickMethod,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const decoded = typeof msg?.content === "string" ? decodeBase64Matches(msg.content) : [];
                if (decoded.length === 0) {
                    native.showToast?.("DecodeBase64: no base64 text found in message", "info");
                    return;
                }
                const joined = decoded.join("\n");
                if (settings.store.clickMethod === "Right") {
                    native.copyToClipboard?.(joined);
                    native.showToast?.("Copied decoded Base64", "success");
                    return;
                }
                ui.modals.confirm({
                    title: "Decoded Base64",
                    body: joined,
                    confirmText: "Copy",
                    onConfirm: () => { native.copyToClipboard?.(joined); },
                });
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
