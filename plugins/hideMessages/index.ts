const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const settings = definePluginSettings({
    hidePopoverButton: {
        type: OptionType.BOOLEAN,
        description: "Hide the hide button in the message popover.",
        default: false,
    },
});

const hiddenMessages = new Set<string>();
const hiddenChannels = new Set<string>();
const cleanups: (() => void)[] = [];

definePlugin({
    name: "HideMessages",
    description: "Temporarily hide messages and DMs until you restart.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "yash", id: "889150838658977874" }],
    settings,

    start() {
        const hideMsg = (event: { channelId?: string; messageId?: string }) => {
            if (!event.messageId || !event.channelId) {
                native.showToast?.("HideMessages: hover a message first or use /hidemsg <id>", "info");
                return;
            }
            hiddenMessages.add(event.messageId);
            messages.updateMessage(event.channelId, event.messageId, { content: "[Hidden Message]", attachments: [], embeds: [] });
            native.showToast?.("Hid message until restart", "success");
        };
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-hide-message", label: "Hide Message", onClick: hideMsg }),
            ui.contextMenus.add("user-context", {
                id: "vc-hide-dm",
                label: "Hide DM",
                onClick(event) {
                    if (!event.channelId) { native.showToast?.("HideMessages: no DM channel in context", "warning"); return; }
                    hiddenChannels.add(event.channelId);
                    native.showToast?.("Hid DM messages until restart", "success");
                },
            }),
        );
        if (!settings.store.hidePopoverButton) {
            cleanups.push(ui.messagePopover.add("hide-message", { label: "Hide", onClick: hideMsg }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        hiddenMessages.clear();
        hiddenChannels.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data) return;
            if (typeof data.id === "string" && hiddenMessages.has(data.id)) return false;
            if (typeof data.channel_id === "string" && hiddenChannels.has(data.channel_id)) return false;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (typeof data?.id === "string" && hiddenMessages.has(data.id)) return false;
        },
    },

    commands: [
        {
            name: "hidemsg",
            description: "Temporarily hide a message ID until restart (or /hidemsg clear)",
            usage: "/hidemsg <messageId|clear>",
            execute(ctx) {
                const arg = (ctx.args[0] || "").trim();
                if (!arg) {
                    messages.sendBotMessage(ctx.channelId, `Hidden messages: ${hiddenMessages.size}. Usage: /hidemsg <messageId|clear>`);
                    return { cancel: true };
                }
                if (arg.toLowerCase() === "clear") {
                    hiddenMessages.clear();
                    hiddenChannels.clear();
                    messages.sendBotMessage(ctx.channelId, "Cleared all temporarily hidden messages.");
                    return { cancel: true };
                }
                hiddenMessages.add(arg);
                messages.updateMessage(ctx.channelId, arg, { content: "[Hidden Message]", attachments: [], embeds: [] });
                messages.sendBotMessage(ctx.channelId, `Hidden message ${arg} until restart.`);
                return { cancel: true };
            },
        },
    ],
});
