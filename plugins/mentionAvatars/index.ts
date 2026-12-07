const { OptionType, definePlugin, definePluginSettings, ui, stores, users, native } = equicord;

const settings = definePluginSettings({
    showAtSymbol: {
        type: OptionType.BOOLEAN,
        description: "Whether the the @ symbol should be displayed on user mentions",
        default: true,
    },
});

function avatarUrlFor(userId: string): { name: string; url: string; } {
    const cached = stores.user(userId);
    const nativeUser = users.get(userId);
    const name = String(cached?.global_name || cached?.username || nativeUser?.globalName || nativeUser?.username || userId);
    const hash = cached?.avatar ? String(cached.avatar) : (nativeUser?.avatar ?? null);
    const url = hash
        ? `https://cdn.discordapp.com/avatars/${userId}/${hash}.${hash.startsWith("a_") ? "gif" : "png"}?size=256`
        : `https://cdn.discordapp.com/embed/avatars/${Number((BigInt(userId) >> 22n) % 6n)}.png`;
    return { name, url };
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "MentionAvatars",
    description: "Shows user avatars and role icons inside mentions",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "SerStars", id: "861631850681729045" },
    ],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("mention-avatars", {
            label: "Mention Avatars",
            showAtSymbol: settings.store.showAtSymbol,
            onClick(event) {
                const mentionedIds = new Set<string>();
                if (event.channelId && event.messageId) {
                    const msg = stores.message(event.channelId, event.messageId);
                    const content = String(msg?.content ?? "");
                    for (const match of content.matchAll(/<@!?(\d+)>/g)) {
                        if (match[1]) mentionedIds.add(match[1]);
                    }
                    if (Array.isArray(msg?.mentions)) {
                        for (const m of msg.mentions) {
                            if (m?.id) mentionedIds.add(String(m.id));
                        }
                    }
                }
                if (!mentionedIds.size && event.userId) mentionedIds.add(event.userId);

                if (mentionedIds.size > 0) {
                    const prefix = settings.store.showAtSymbol ? "@" : "";
                    const entries = [...mentionedIds].map(id => {
                        const info = avatarUrlFor(id);
                        return `${prefix}${info.name}: ${info.url}`;
                    });
                    native.copyToClipboard?.(entries.join("\n"));
                    ui.modals.alert("Mentioned User Avatars", entries.join("\n"));
                    native.showToast?.(`Copied ${entries.length} avatar URL(s).`, "success");
                    return;
                }

                settings.store.showAtSymbol = !settings.store.showAtSymbol;
                native.showToast?.(
                    `MentionAvatars: @ symbol ${settings.store.showAtSymbol ? "shown" : "hidden"}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
