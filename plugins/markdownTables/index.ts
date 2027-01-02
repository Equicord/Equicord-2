import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { createNativeRuleSet, type NativeRuleSet } from "@api/MessageRules";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

import { parseTables } from "./parser";

const raw = new Set<string>();
let rules: NativeRuleSet<Equicord.MarkdownTable> | undefined;

// Phoenix parses and draws the selected tables itself. Anything it cannot
// render natively keeps the original message text.
function syncRule(channelId: string, messageId: string, source: string, startLines: number[]) {
    if (!rules) return;
    if (!startLines.length) return rules.delete(messageId);
    rules.set(messageId, { id: messageId, channelId, messageId, source, startLines });
}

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
        // Phoenix allows 64 native table registrations per plugin. Keep the most recently rendered rows.
        rules = createNativeRuleSet({ owner: "MarkdownTables", limit: 64, scope: "message", add: (_, rule) => equicord.ui.markdown.addTable(rule) });
        addMessageAccessory("MarkdownTables", ({ message, messageId, channelId }) => {
            if (!rules || rules.unavailable || typeof message.content !== "string") return null;
            const tables = parseTables(message.content).filter(table => table.header);
            const shown = tables.filter(({ start }) => settings.store.hideToggle || !raw.has(`${messageId}:${start}`));
            syncRule(channelId, messageId, message.content, shown.map(({ start }) => start));
            if (settings.store.hideToggle || (!rules.has(messageId) && !tables.some(({ start }) => raw.has(`${messageId}:${start}`)))) return null;
            const nodes: Equicord.UiNode[] = tables.map(({ start }) => ({
                type: "button",
                id: `table-${messageId}-${start}`,
                label: raw.has(`${messageId}:${start}`) ? "Table" : "Raw",
                size: "small",
                variant: "secondary",
                action: String(start),
            }));
            return nodes.length ? { type: "row", gap: 6, children: nodes } : null;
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
        rules?.dispose();
        rules = undefined;
    },
});
