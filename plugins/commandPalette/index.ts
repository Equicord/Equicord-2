const { OptionType, definePlugin, definePluginSettings, commands, ui, storage, messages } = equicord;

const HOTKEY_KEY = "hotkey";

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.COMPONENT,
        description: "Hotkey to open Command Palette",
        render(): Equicord.UiNode {
            const current = storage.get<string>(HOTKEY_KEY, "Ctrl+Shift+P");
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Command Palette shortcut:", color: "muted" },
                    {
                        type: "input",
                        id: "cp-hotkey",
                        value: current,
                        placeholder: "Ctrl+Shift+P",
                        action: "set-hotkey",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                storage.set(HOTKEY_KEY, value.trim() || "Ctrl+Shift+P");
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

definePlugin({
    name: "CommandPalette",
    description: "Raycast style command palette for running actions anywhere in Discord",
    tags: ["Customisation", "Commands", "Shortcuts"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        removeHeader = ui.headerBar.add("command-palette", {
            label: "Command Palette",
            hotkey: storage.get<string>(HOTKEY_KEY, "Ctrl+Shift+P"),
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
            usage: "/palette [query]",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                const all = commands.list();
                const filtered = q
                    ? all.filter(c =>
                        c.name.toLowerCase().includes(q) ||
                        c.plugin.toLowerCase().includes(q) ||
                        c.description.toLowerCase().includes(q))
                    : all;
                const lines = filtered.slice(0, 15).map(c => `/${c.name} (${c.plugin}) — ${c.description}`);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length
                        ? `CommandPalette (${filtered.length} match(es)):\n${lines.join("\n")}`
                        : `No commands matching "${q}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
