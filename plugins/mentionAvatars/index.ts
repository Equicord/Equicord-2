import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, users, native } = equicord;

let removeDeco: (() => void) | null = null;

const settings = definePluginSettings({
    showAtSymbol: {
        type: OptionType.BOOLEAN,
        description: "Whether the the @ symbol should be displayed on user mentions",
        default: true,
        onChange(value: boolean) {
            if (removeDeco) {
                ui.messageDecorations.update("mention-avatars", { showAtSymbol: value });
            }
        },
    },
});

function defaultAvatarIndex(userId: string): number {
    if (!/^\d+$/.test(userId)) return 0;
    try {
        return Number((BigInt(userId) >> 22n) % 6n);
    } catch {
        return 0;
    }
}

function avatarUrlFor(userId: string): { name: string; url: string } {
    const cached = stores.user(userId);
    const nativeUser = users.get(userId);
    const name = String(cached?.global_name || cached?.username || nativeUser?.globalName || nativeUser?.username || userId);
    const hash = cached?.avatar ? String(cached.avatar) : (nativeUser?.avatar ?? null);
    const url = hash
        ? `https://cdn.discordapp.com/avatars/${userId}/${hash}.${hash.startsWith("a_") ? "gif" : "png"}?size=256`
        : `https://cdn.discordapp.com/embed/avatars/${defaultAvatarIndex(userId)}.png`;
    return { name, url };
}

function roleIconFor(roleId: string, guildId?: string): { name: string; url: string | null } {
    const guild = guildId ? stores.guild(guildId) : undefined;
    const roles: Record<string, any>[] = Array.isArray(guild?.roles) ? guild.roles : [];
    const role = roles.find(r => String(r?.id) === roleId);
    const name = String(role?.name || roleId);
    const url = role?.icon
        ? `https://cdn.discordapp.com/role-icons/${roleId}/${role.icon}.webp?size=24&quality=lossless`
        : null;
    return { name, url };
}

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
            icon: "icons/UserCircle.svg",
            label: "Mention Avatars",
            tooltip: "View user avatars and role icons from mentions",
            showAtSymbol: settings.store.showAtSymbol,
            async onClick(event) {
                const mentionedUserIds = new Set<string>();
                const mentionedRoleIds = new Set<string>();
                let guildId = event.guildId;

                if (event.channelId && event.messageId) {
                    const msg = await getContextMessage(event);
                    guildId ??= msg?.guild_id ?? stores.channel(event.channelId)?.guild_id;
                    const content = String(msg?.content ?? "");
                    for (const match of content.matchAll(/<@!?(\d+)>/g)) {
                        if (match[1]) mentionedUserIds.add(match[1]);
                    }
                    for (const match of content.matchAll(/<@&(\d+)>/g)) {
                        if (match[1]) mentionedRoleIds.add(match[1]);
                    }
                    if (Array.isArray(msg?.mentions)) {
                        for (const m of msg.mentions) {
                            if (m?.id) mentionedUserIds.add(String(m.id));
                        }
                    }
                    if (Array.isArray(msg?.mention_roles)) {
                        for (const r of msg.mention_roles) {
                            if (r) mentionedRoleIds.add(String(r));
                        }
                    }
                }

                const prefix = settings.store.showAtSymbol ? "@" : "";
                const entries: string[] = [];
                for (const id of mentionedUserIds) {
                    const info = avatarUrlFor(id);
                    entries.push(`${prefix}${info.name}: ${info.url}`);
                }
                for (const roleId of mentionedRoleIds) {
                    const role = roleIconFor(roleId, guildId);
                    entries.push(`${prefix}${role.name} (role): ${role.url ?? "default icon"}`);
                }

                if (entries.length > 0) {
                    const out = entries.join("\n");
                    native.copyToClipboard?.(out);
                    ui.modals.alert("Mentioned Avatars & Role Icons", out);
                    native.showToast?.(`Copied ${entries.length} mention icon(s).`, "success");
                    return;
                }

                native.showToast?.("This message has no user or role mentions.", "info");
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
