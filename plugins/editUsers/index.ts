const { definePlugin, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "EditUsers_overrides";

interface UserOverride {
    username?: string;
    usernameColor?: string;
    avatarUrl?: string;
    pronouns?: string;
}

let overrides: Record<string, UserOverride> = {};
let removeMenu: (() => void) | null = null;

function applyToAuthor(author: Record<string, any> | undefined): boolean {
    if (!author || typeof author.id !== "string") return false;
    const ov = overrides[author.id];
    if (!ov) return false;
    let changed = false;
    if (ov.username) {
        author.global_name = ov.username;
        author.username = ov.username;
        changed = true;
    }
    return changed;
}

definePlugin({
    name: "EditUsers",
    description: "Customize how users appear in your Discord client.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],

    async start() {
        const saved = await dataStore.get<Record<string, UserOverride>>(STORE_KEY);
        if (saved && typeof saved === "object") overrides = { ...saved };
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/Pencil.svg",
            id: "vc-edit-user",
            label: "Edit User",
            onClick(event) {
                const userId = event.userId || "";
                if (!userId) {
                    const entries = Object.entries(overrides);
                    ui.modals.alert(
                        "Edit Users",
                        entries.length
                            ? entries.slice(0, 15).map(([id, ov]) => `• ${id} → "${ov.username || "(custom)"}"`).join("\n")
                            : "No local user overrides set. Use /edituser <userId> <newName|clear>.",
                    );
                    return;
                }

                const user = stores.user(userId);
                const realName = user?.global_name || user?.username || userId;
                const current = overrides[userId];
                const clip = (native.readClipboard?.() ?? "").trim();
                const hasClipboardName = clip.length > 0 && clip.length <= 32 && !/[\r\n]/.test(clip);

                if (hasClipboardName && clip !== current?.username) {
                    ui.modals.confirm({
                        title: `Edit User — ${realName}`,
                        body: `Locally rename ${realName} (${userId}) to "${clip}"?${current?.username ? `\nCurrent override: "${current.username}"` : ""}`,
                        confirmText: "Apply Name",
                        onConfirm() {
                            overrides[userId] = { ...(overrides[userId] ?? {}), username: clip };
                            void dataStore.set(STORE_KEY, overrides);
                            native.showToast?.(`EditUsers: locally renamed ${realName} to "${clip}".`, "success");
                        },
                    });
                    return;
                }

                if (current?.username) {
                    ui.modals.confirm({
                        title: `Edit User — ${realName}`,
                        body: `Current local override for ${realName}: "${current.username}".\nCopy a new display name (<=32 chars) to clipboard to change it, or confirm to clear.`,
                        confirmText: "Clear Override",
                        onConfirm() {
                            delete overrides[userId];
                            void dataStore.set(STORE_KEY, overrides);
                            native.showToast?.(`EditUsers: cleared local override for ${realName}.`, "info");
                        },
                    });
                    return;
                }

                const cmd = `/edituser ${userId} `;
                native.copyToClipboard?.(cmd);
                native.showToast?.("Copied /edituser command template to clipboard.", "info");
                ui.modals.alert(
                    `Edit User — ${realName}`,
                    `No local override is set for ${realName} (${userId}).\nCopy a display name (<=32 chars) to your clipboard and click "Edit User" again, or paste "${cmd}<newName>" in chat.`,
                );
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToAuthor(data.author);
            if (data.author?.id && overrides[data.author.id]?.username && data.member && typeof data.member === "object") {
                data.member.nick = overrides[data.author.id].username;
                changed = true;
            }
            if (changed) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (data && applyToAuthor(data.author)) return data;
        },
    },

    commands: [
        {
            name: "edituser",
            description: "Set or clear a local display name override for a user",
            usage: "/edituser <userId> <newName|clear>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                const rest = ctx.args.slice(1).join(" ").trim();
                if (!userId || !rest) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /edituser <userId> <newName|clear>");
                    return { cancel: true };
                }
                if (rest.toLowerCase() === "clear") {
                    delete overrides[userId];
                    void dataStore.set(STORE_KEY, overrides);
                    messages.sendBotMessage(ctx.channelId, `EditUsers: cleared override for ${userId}.`);
                    return { cancel: true };
                }
                if (rest.length > 32 || /[\r\n]/.test(rest)) return { reply: "Enter a single-line name of up to 32 characters." };
                overrides[userId] = { ...(overrides[userId] ?? {}), username: rest };
                void dataStore.set(STORE_KEY, overrides);
                messages.sendBotMessage(ctx.channelId, `EditUsers: locally renamed ${userId} to "${rest}".`);
                return { cancel: true };
            },
        },
    ],
});
