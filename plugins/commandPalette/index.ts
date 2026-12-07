import { evaluateExpression, fuzzyScore } from "./evaluator";

const {
    OptionType,
    definePlugin,
    definePluginSettings,
    commands,
    ui,
    storage,
    messages,
    native,
    userSettings,
    RestAPI,
    stores,
} = equicord;

const HOTKEY_KEY = "hotkey";
const DEFAULT_HOTKEY = "Ctrl+Shift+P";

const STATUS_LABELS: Record<string, string> = {
    online: "Online",
    idle: "Idle",
    dnd: "Do Not Disturb",
    invisible: "Invisible",
};

const BUILTIN_ACTIONS = [
    { name: "palette status <online|idle|dnd|invisible>", plugin: "CommandPalette", description: "Set Discord status" },
    { name: "palette dm <userId> <message>", plugin: "CommandPalette", description: "Send a direct message to a user" },
    { name: "palette devtools", plugin: "CommandPalette", description: "Toggle Developer Tools" },
    { name: "palette <math expression>", plugin: "CommandPalette", description: "Evaluate a math expression (e.g. 25% of 400, sqrt(144))" },
];

function currentHotkey(): string {
    return storage.get<string>(HOTKEY_KEY, DEFAULT_HOTKEY) || DEFAULT_HOTKEY;
}

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.COMPONENT,
        description: "Open palette hotkey",
        render(): Equicord.UiNode {
            const current = currentHotkey();
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Open palette hotkey", weight: 600 },
                    {
                        type: "input",
                        id: "cp-hotkey",
                        value: current,
                        placeholder: DEFAULT_HOTKEY,
                        action: "set-hotkey",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const next = value.trim() || DEFAULT_HOTKEY;
                storage.set(HOTKEY_KEY, next);
                ui.headerBar.update("command-palette", {
                    tooltip: `Command Palette (${next})`,
                    hotkey: next,
                });
            }
        },
    },
    closeAfterExecute: {
        description: "Close the palette after running a command.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

let removeHeader: (() => void) | null = null;

async function runSendDm(channelId: string, userId: string, content: string): Promise<void> {
    try {
        const dmRes = await RestAPI.post<{ id?: string }>({
            url: "/users/@me/channels",
            body: { recipient_id: userId },
        });
        const dmChannelId = dmRes.body?.id;
        if (!dmChannelId) {
            native.showToast?.("Unable to open a DM with that user.", "danger");
            return;
        }
        await RestAPI.post({
            url: `/channels/${dmChannelId}/messages`,
            body: { content },
        });
        const user = stores.user(userId);
        const label = user?.global_name || user?.globalName || user?.username || userId;
        native.showToast?.(`Message sent to ${label}.`, "success");
    } catch {
        messages.sendBotMessage(channelId, `CommandPalette: Failed to send DM to ${userId}.`);
    }
}

definePlugin({
    name: "CommandPalette",
    description: "Raycast style command palette for running actions anywhere in Discord",
    tags: ["Customisation", "Commands", "Shortcuts"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        const hotkey = currentHotkey();
        removeHeader = ui.headerBar.add("command-palette", {
            icon: "icons/MagnifyingGlass.svg",
            tooltip: `Command Palette (${hotkey})`,
            hotkey,
            onClick() {
                const shortcut = currentHotkey();
                const all = commands.list();
                const lines = all.slice(0, 20).map(c => `/${c.name} (${c.plugin}) — ${c.description}`);
                const summary = [
                    `Shortcut: ${shortcut} | Registered commands: ${all.length}`,
                    lines.length ? `\n${lines.join("\n")}` : "\nNo slash commands registered.",
                    all.length > 20 ? `\n...and ${all.length - 20} more (use /palette <query> to filter).` : null,
                ].filter((line): line is string => Boolean(line)).join("\n");

                ui.modals.confirm({
                    title: `Command Palette (${all.length})`,
                    body: summary,
                    confirmText: "Copy Command List",
                    onConfirm() {
                        const text = all.map(c => `/${c.name} (${c.plugin}) — ${c.description}`).join("\n");
                        native.copyToClipboard?.(text || "No commands registered.");
                        native.showToast?.(`Copied ${all.length} command(s) to clipboard.`, "success");
                    },
                });
            },
        });
    },

    stop() {
        removeHeader?.();
        removeHeader = null;
    },

    commands: [
        {
            name: "palette",
            description: "Search all registered Equicord commands and actions",
            usage: "/palette [query | math | status <state> | dm <userId> <msg> | devtools]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const lower = raw.toLowerCase();

                if (lower === "devtools") {
                    native.toggleDevTools?.();
                    return { cancel: true };
                }

                if (lower.startsWith("status ")) {
                    const target = lower.slice(7).trim();
                    const label = STATUS_LABELS[target];
                    if (!label) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette status <online|idle|dnd|invisible>");
                        return { cancel: true };
                    }
                    void userSettings.update({ status: target })
                        .then(() => native.showToast?.(`Status set to ${label}.`, "success"))
                        .catch(() => native.showToast?.("Failed to update status.", "danger"));
                    return { cancel: true };
                }

                if (lower.startsWith("dm ")) {
                    const rest = raw.slice(3).trim();
                    const spaceIdx = rest.indexOf(" ");
                    const rawTarget = (spaceIdx === -1 ? rest : rest.slice(0, spaceIdx)).replace(/^<@!?(\d+)>$/, "$1");
                    const text = spaceIdx === -1 ? "" : rest.slice(spaceIdx + 1).trim();
                    if (!/^\d{17,20}$/.test(rawTarget) || !text) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette dm <userId> <message>");
                        return { cancel: true };
                    }
                    void runSendDm(ctx.channelId, rawTarget, text);
                    return { cancel: true };
                }

                const calc = raw ? evaluateExpression(raw) : null;
                if (calc) {
                    native.copyToClipboard?.(calc.plain);
                    messages.sendBotMessage(ctx.channelId, `${raw} = ${calc.formatted} (copied to clipboard)`);
                    return { cancel: true };
                }

                const all = [
                    ...commands.list(),
                    ...BUILTIN_ACTIONS,
                ];

                const ranked = raw
                    ? all
                        .map(item => ({
                            item,
                            score: Math.max(
                                fuzzyScore(raw, item.name),
                                fuzzyScore(raw, item.description) * 0.7,
                                fuzzyScore(raw, item.plugin) * 0.5,
                            ),
                        }))
                        .filter(entry => entry.score > 0)
                        .sort((a, b) => b.score - a.score)
                        .map(entry => entry.item)
                    : all;

                const lines = ranked.slice(0, 15).map(c => `/${c.name} (${c.plugin}) — ${c.description}`);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length
                        ? `CommandPalette (${ranked.length} match(es)):\n${lines.join("\n")}`
                        : `No commands matching "${raw}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
