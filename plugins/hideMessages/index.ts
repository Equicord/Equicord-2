import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native, stores } = equicord;

const settings = definePluginSettings({
    hidePopoverButton: {
        type: OptionType.BOOLEAN,
        description: "Hide the hide button in the message popover.",
        default: false,
    },
});

const hiddenMessages = new Map<string, { channelId: string; original: Record<string, unknown>; }>();
const hiddenChannels = new Set<string>();
const cleanups: (() => void)[] = [];

async function hideMessage(event: { channelId?: string; messageId?: string; }): Promise<string> {
    const { channelId, messageId } = event;
    if (!channelId || !messageId) return "Select a message first.";
    if (hiddenMessages.has(messageId)) return "This message is already hidden.";
    const original = await getContextMessage(event);
    if (!original) return "Could not find the selected message.";
    if (!cleanups.length) return "HideMessages is disabled.";
    if (hiddenMessages.has(messageId)) return "This message is already hidden.";
    hiddenMessages.set(messageId, { channelId, original });
    messages.updateMessage(channelId, messageId, { content: "[Hidden Message]", attachments: [], embeds: [], components: [], sticker_items: [], message_snapshots: [] });
    return "Saved the temporary hide for this message.";
}

function clearHiddenMessages() {
    for (const [messageId, { channelId, original }] of hiddenMessages) {
        messages.updateMessage(channelId, messageId, original);
    }
    hiddenMessages.clear();
    hiddenChannels.clear();
}

definePlugin({
    name: "HideMessages",
    description: "Temporarily hide messages and DMs until you restart.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "yash", id: "889150838658977874" }],
    settings,

    start() {
        const hideMsg = async (event: Equicord.UiClickEvent) => {
            native.showToast?.(await hideMessage(event), "info");
        };
        cleanups.push(
            ui.contextMenus.add("message", { icon: "icons/EyeSlash.svg", id: "vc-hide-message", label: "Hide Message", onClick: hideMsg }),
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-hide-dm",
                label: "Hide DM",
                onClick(event) {
                    const channel = event.channelId ? stores.channel(event.channelId) : undefined;
                    const dm = channel?.type === 1 ? channel : event.userId
                        ? stores.channels().find(candidate => candidate.type === 1
                            && (candidate.recipient_ids?.includes(event.userId)
                                || candidate.recipients?.some((user: { id: string; }) => user.id === event.userId)))
                        : undefined;
                    if (!dm) {
                        native.showToast?.("No direct message channel in context.", "warning");
                        return;
                    }
                    const isHidden = !hiddenChannels.delete(dm.id);
                    if (isHidden) hiddenChannels.add(dm.id);
                    native.showToast?.(isHidden ? "Paused incoming messages for this DM." : "Resumed incoming messages for this DM.", "info");
                },
            }),
        );
        if (!settings.store.hidePopoverButton) {
            cleanups.push(ui.messagePopover.add("hide-message", { icon: "icons/EyeSlash.svg", tooltip: "Hide Message", label: "Hide", onClick: hideMsg }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        clearHiddenMessages();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data) return;
            if (typeof data.id === "string" && hiddenMessages.has(data.id)) return false;
            if (typeof data.channel_id === "string" && hiddenChannels.has(data.channel_id)) return false;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const hidden = typeof data?.id === "string" ? hiddenMessages.get(data.id) : undefined;
            if (!hidden) return;
            Object.assign(hidden.original, data);
            return false;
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
                    clearHiddenMessages();
                    messages.sendBotMessage(ctx.channelId, "Cleared all temporarily hidden messages.");
                    return { cancel: true };
                }
                if (hiddenMessages.has(arg)) {
                    messages.sendBotMessage(ctx.channelId, "This message is already hidden.");
                    return { cancel: true };
                }
                const cached = stores.message(ctx.channelId, arg);
                hiddenMessages.set(arg, {
                    channelId: ctx.channelId,
                    original: cached ? { ...cached } : { id: arg, channel_id: ctx.channelId },
                });
                if (cached) {
                    messages.updateMessage(ctx.channelId, arg, {
                        content: "[Hidden Message]",
                        attachments: [],
                        embeds: [],
                        components: [],
                        sticker_items: [],
                        message_snapshots: [],
                    });
                }
                messages.sendBotMessage(ctx.channelId, "Saved the temporary hide for this message.");
                return { cancel: true };
            },
        },
    ],
});
