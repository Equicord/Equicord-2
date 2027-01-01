import { ChannelStore, PermissionStore } from "@api/Stores";
import { PermissionsBits } from "@utils/constants";
import { avatarUrlFor } from "@utils/mentionAccessory";

interface InlineContext {
    guildId?: string;
    roles?: { id: string; name?: string }[];
    mentions: Record<string, any>[];
    size: number;
    header?: boolean;
}

export function inlineMarkdown(content: string, { guildId, roles, mentions, size, header }: InlineContext) {
    const nodes: Equicord.UiNode[] = [];
    let width = 0;
    const tokens = [...content.matchAll(/\\.|``([^\n]*?)``|`([^`\n]*)`|\*\*|<@!?(\d{1,20})>|<(a?):(\w+):(\d{1,20})>|<(#|@&)(\d{1,20})>|$/g)];
    if (tokens.length > 128) return { nodes: [{ type: "text" as const, text: content, size }], width: content.length * 8 };
    const lastBold = tokens.findLastIndex(token => token[0] === "**");
    let bold = false;
    let cursor = 0;
    for (const [i, token] of tokens.entries()) {
        const [match, double, single, userId, animated, name, emojiId, kind, id] = token;
        if (match.startsWith("\\") || (i === lastBold && !bold)) continue;
        const plain = content.slice(cursor, token.index);
        if (plain || !content) {
            const weight = bold || header ? 600 : 400;
            nodes.push({ type: plain.includes("<t:") ? "markdown" : "text", text: plain, size, weight });
            width += plain.length * 8;
        }
        if (!match) break;
        cursor = token.index + match.length;
        if (match === "**") {
            bold = !bold;
        } else if (userId) {
            const user = mentions.find(mention => mention?.id === userId);
            const display = avatarUrlFor(userId, user).name;
            nodes.push({ type: "user_mention", userId, name: display });
            width += (display.length + 2) * 8;
        } else if (kind) {
            let text = match;
            if (kind === "@&") {
                const role = Array.isArray(roles) ? roles.find(r => r?.id === id) : undefined;
                if (role?.name) text = `@${role.name}`;
            } else {
                const target = ChannelStore.getChannel(id);
                if (target?.name && guildId && target.guild_id === guildId && PermissionStore.can(PermissionsBits.VIEW_CHANNEL, target)) {
                    text = `#${target.name}`;
                }
            }
            nodes.push({ type: "text", text, size, color: text === match ? "text" : "link" });
            width += text.length * 8;
        } else if (emojiId) {
            nodes.push({
                type: "image", size: 18, tooltip: `:${name}:`, animated: !!animated,
                src: `https://cdn.discordapp.com/emojis/${emojiId}.${animated ? "gif" : "png"}?size=32`,
            });
            width += 18;
        } else {
            const text = double ?? single;
            nodes.push({ type: "code", inline: true, text, size });
            width += text.length * 8 + 4;
        }
    }
    return { nodes, width };
}
