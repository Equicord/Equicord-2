import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore } from "@api/Stores";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { avatarUrlFor } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

import { parseTables } from "./parser";

const raw = new Set<string>();

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
        onChange() {
            raw.clear();
            refreshMessageAccessories();
        },
    },
});

definePlugin({
    name: "MarkdownTables",
    description: "Render GitHub-style markdown tables in Discord messages.",
    tags: ["Chat", "Appearance"],
    authors: [EquicordDevs.yafyx],
    settings,
    start() {
        addMessageAccessory("MarkdownTables", ({ message, messageId, channel, channelId }) => {
            if (typeof message.content !== "string") return null;
            const tables = parseTables(message.content);
            if (!tables.length) return null;
            const guildId = channel?.guild_id ?? ChannelStore.getChannel(channelId)?.guild_id ?? message.guild_id;
            const roles = guildId && message.content.includes("<@&") ? GuildStore.getGuild(guildId)?.roles : undefined;
            const mentions = Array.isArray(message.mentions) ? message.mentions : [];
            const nodes: Equicord.UiNode[] = [];
            let remaining = 256;
            for (const { start, header, align, rows } of tables) {
                remaining -= align.length * rows.length;
                if (remaining < 0) break;
                if (!settings.store.hideToggle) {
                    const hidden = raw.has(`${messageId}:${start}`);
                    nodes.push({
                        type: "button",
                        id: `table-${messageId}-${start}`,
                        label: hidden ? "Table" : "Raw",
                        size: "small",
                        variant: "secondary",
                        action: String(start),
                    });
                    if (hidden) continue;
                }
                const widths = align.map(() => 48);
                const cells = rows.map((row, index) => align.map((_, column) => {
                    const cell = row[column] ?? "";
                    const nodes: Equicord.UiNode[] = [];
                    let width = 0;
                    if (cell.includes("\n")) {
                        nodes.push({ type: "markdown", text: cell, size: 13, weight: header && !index ? 600 : 400 });
                        width = Math.max(...cell.split("\n").map(line => line.length * 8));
                    } else {
                        const tokens = [...cell.matchAll(/\\.|``([^\n]*?)``|`([^`\n]*)`|\*\*|<@!?(\d{1,20})>|<(a?):(\w+):(\d{1,20})>|<(#|@&)(\d{1,20})>|$/g)];
                        const lastBold = tokens.findLastIndex(token => token[0] === "**");
                        let bold = false;
                        let cursor = 0;
                        for (const [i, token] of tokens.entries()) {
                            const [match, double, single, userId, animated, name, emojiId, kind, id] = token;
                            if (match.startsWith("\\") || (i === lastBold && !bold)) continue;
                            const plain = cell.slice(cursor, token.index);
                            if (plain || !cell) {
                                const weight = bold || (header && !index) ? 600 : 400;
                                nodes.push({ type: plain.includes("<t:") ? "markdown" : "text", text: plain, size: 13, weight });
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
                                    const role = Array.isArray(roles) && roles.find(r => r?.id === id);
                                    if (role?.name) text = `@${role.name}`;
                                } else {
                                    const target = ChannelStore.getChannel(id);
                                    if (target?.name && guildId && target.guild_id === guildId && PermissionStore.can(PermissionsBits.VIEW_CHANNEL, target)) {
                                        text = `#${target.name}`;
                                    }
                                }
                                nodes.push({ type: "text", text, size: 13, color: text === match ? "text" : "link" });
                                width += text.length * 8;
                            } else if (emojiId) {
                                nodes.push({
                                    type: "image", size: 18, tooltip: `:${name}:`, animated: !!animated,
                                    src: `https://cdn.discordapp.com/emojis/${emojiId}.${animated ? "gif" : "png"}?size=32`,
                                });
                                width += 18;
                            } else {
                                const text = double ?? single;
                                nodes.push({ type: "code", inline: true, text, size: 13 });
                                width += text.length * 8 + 4;
                            }
                        }
                    }
                    widths[column] = Math.min(240, Math.max(widths[column], width + 8));
                    return nodes;
                }));
                const children: Equicord.UiNode[] = [];
                for (const [index, row] of cells.entries()) {
                    if (index) children.push({ type: "divider" });
                    children.push({
                        type: "row",
                        gap: 10,
                        children: align.map((justify, column) => ({
                            type: "row", gap: 0, width: widths[column], justify, children: row[column],
                        })),
                    });
                }
                const scrollWidth = widths.reduce((sum, width) => sum + width, 0) + (widths.length - 1) * 10 + 18;
                nodes.push({ type: "card", gap: 5, scrollWidth, children });
            }
            return nodes;
        }, undefined, ({ action, messageId }) => {
            if (!messageId || !action || settings.store.hideToggle) return;
            const key = `${messageId}:${action}`;
            if (!raw.delete(key)) {
                if (raw.size >= 512) raw.delete(raw.values().next().value!);
                raw.add(key);
            }
            refreshMessageAccessories(messageId);
        });
    },
    stop() {
        raw.clear();
        removeMessageAccessory("MarkdownTables");
    },
});
