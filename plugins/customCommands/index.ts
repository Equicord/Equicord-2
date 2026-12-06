const { OptionType, definePlugin, definePluginSettings, native } = equicord;

interface Tag {
    name: string;
    message: string;
}

const ArgumentRegex = /\{\{(.+?)\}\}/g;

let draftName = "";
let draftMessage = "";

function getTagsMap(): Record<string, Tag> {
    const raw = settings.store.tagsList;
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    return raw as Record<string, Tag>;
}

function saveTagsMap(map: Record<string, Tag>): void {
    settings.store.tagsList = { ...map };
}

function renderTag(tag: Tag, rawArgs: string): string {
    const provided = new Map<string, string>();
    const positional: string[] = [];
    for (const token of rawArgs.trim().split(/\s+/).filter(Boolean)) {
        const eq = token.indexOf("=");
        if (eq > 0) {
            provided.set(token.slice(0, eq).toLowerCase(), token.slice(eq + 1));
        } else {
            positional.push(token);
        }
    }
    let posIdx = 0;
    return tag.message
        .replace(ArgumentRegex, (fullMatch, expr: string) => {
            const [rawKey, defaultValue] = expr.split("=").map(s => s.trim());
            const key = rawKey.toLowerCase();
            if (provided.has(key)) return provided.get(key)!;
            if (posIdx < positional.length) return positional[posIdx++];
            return defaultValue ?? fullMatch;
        })
        .replace(/\\n/g, "\n");
}

function renderTagManager(): Equicord.UiNode {
    const tags = Object.values(getTagsMap());
    const children: Equicord.UiNode[] = [
        { type: "heading", title: "Create Custom Command / Tag", description: "Use /<name> in chat to expand a tag. Supports {{arg=default}} placeholders and \\n newlines." },
        {
            type: "row",
            gap: 12,
            children: [
                { type: "text", text: "Command Name", size: 13, weight: 600, color: "muted", width: 136 },
                { type: "input", id: "cc-name", value: draftName, placeholder: "e.g. shrug", action: "draftName" },
            ],
        },
        {
            type: "row",
            gap: 12,
            children: [
                { type: "text", text: "Response", size: 13, weight: 600, color: "muted", width: 136 },
                { type: "input", id: "cc-msg", value: draftMessage, placeholder: "Message content (supports {{arg=default}})", action: "draftMessage" },
            ],
        },
        {
            type: "row",
            gap: 8,
            children: [
                {
                    type: "button",
                    id: "cc-add",
                    label: "Add Tag",
                    variant: "primary",
                    size: "small",
                    disabled: !draftName.trim() || !draftMessage.trim(),
                    action: "add",
                },
            ],
        },
    ];

    if (tags.length > 0) {
        children.push({ type: "divider" });
        children.push({ type: "heading", title: `Saved Tags (${tags.length})` });
        for (const tag of tags) {
            children.push({
                type: "card",
                gap: 4,
                padding: 10,
                bordered: true,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "text", text: `/${tag.name}`, size: 14, weight: 700, color: "text" },
                            {
                                type: "button",
                                id: `cc-del-${tag.name}`,
                                label: "Delete",
                                variant: "danger",
                                size: "small",
                                action: `delete:${tag.name}`,
                            },
                        ],
                    },
                    { type: "text", text: tag.message.slice(0, 140), size: 12, color: "muted" },
                ],
            });
        }
    }

    return { type: "stack", gap: 10, children };
}

const settings = definePluginSettings({
    tagsList: {
        type: OptionType.CUSTOM,
        description: "Saved custom commands / tags",
        default: {} as Record<string, Tag>,
    },
    tagComponent: {
        type: OptionType.COMPONENT,
        description: "Manage custom commands / tags",
        render: () => renderTagManager(),
        onAction: (action, value) => {
            if (action === "draftName") {
                draftName = value ?? "";
            } else if (action === "draftMessage") {
                draftMessage = value ?? "";
            } else if (action === "add") {
                const name = draftName.trim().toLowerCase().replace(/^\/+/, "");
                const msg = draftMessage.trim();
                if (!name || !msg) return;
                const map = getTagsMap();
                map[name] = { name, message: msg };
                saveTagsMap(map);
                draftName = "";
                draftMessage = "";
            } else if (action.startsWith("delete:")) {
                const name = action.slice("delete:".length);
                const map = getTagsMap();
                delete map[name];
                saveTagsMap(map);
            }
        },
    },
});

definePlugin({
    name: "CustomCommands",
    description: "Allows you to create custom slash commands / tags",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Luny", id: "821472922140803112" },
    ],
    tags: ["Commands", "Customisation", "Utility"],
    settings,

    onBeforeMessageSend(_channelId, message) {
        const raw = message.content?.trim();
        if (!raw || !raw.startsWith("/")) return;

        // Built-in /tags management commands
        if (raw === "/tags list") {
            const tags = Object.values(getTagsMap());
            native.showToast?.(
                tags.length > 0
                    ? `Tags: ${tags.map(t => `/${t.name}`).join(", ")}`
                    : "Woops! There are no tags yet, add one in CustomCommands settings or /tags create <name> <message>.",
            );
            return { cancel: true };
        }
        const createMatch = raw.match(/^\/tags\s+create\s+(\S+)\s+([\s\S]+)$/i);
        if (createMatch) {
            const name = createMatch[1].toLowerCase().replace(/^\/+/, "");
            const body = createMatch[2].trim();
            const map = getTagsMap();
            map[name] = { name, message: body };
            saveTagsMap(map);
            native.showToast?.(`Created tag /${name}!`);
            return { cancel: true };
        }
        const delMatch = raw.match(/^\/tags\s+delete\s+(\S+)$/i);
        if (delMatch) {
            const name = delMatch[1].toLowerCase().replace(/^\/+/, "");
            const map = getTagsMap();
            if (!map[name]) {
                native.showToast?.(`A Tag with the name ${name} does not exist!`);
            } else {
                delete map[name];
                saveTagsMap(map);
                native.showToast?.(`Successfully deleted the tag ${name}!`);
            }
            return { cancel: true };
        }

        // Expand matching custom /<tag>
        const m = raw.match(/^\/(\S+)(?:\s+([\s\S]*))?$/);
        if (!m) return;
        const name = m[1].toLowerCase();
        const tag = getTagsMap()[name];
        if (!tag) return;

        message.content = renderTag(tag, m[2] ?? "");
    },
});
