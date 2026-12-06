const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const ACTION_OPTS = [
    { label: "None", value: "NONE" },
    { label: "Edit", value: "EDIT" },
    { label: "Reply", value: "REPLY" },
    { label: "Delete", value: "DELETE" },
    { label: "React", value: "REACT" },
    { label: "Copy Content", value: "COPY_CONTENT" },
    { label: "Copy Link", value: "COPY_LINK" },
    { label: "Copy ID", value: "COPY_ID" },
    { label: "Quote", value: "QUOTE" },
] as const;

const MODIFIER_OPTS = [
    { label: "None", value: "NONE" },
    { label: "Shift", value: "SHIFT" },
    { label: "Ctrl", value: "CTRL" },
    { label: "Alt", value: "ALT" },
    { label: "Backspace", value: "BACKSPACE" },
] as const;

const settings = definePluginSettings({
    singleClickAction: { type: OptionType.SELECT, description: "Action on single click (your messages)", options: ACTION_OPTS, default: "DELETE" },
    singleClickModifier: { type: OptionType.SELECT, description: "Modifier required for single click action (your messages)", options: MODIFIER_OPTS, default: "BACKSPACE" },
    singleClickOthersAction: { type: OptionType.SELECT, description: "Action on single click (others' messages)", options: ACTION_OPTS, default: "DELETE" },
    singleClickOthersModifier: { type: OptionType.SELECT, description: "Modifier required for single click action (others' messages)", options: MODIFIER_OPTS, default: "BACKSPACE" },
    doubleClickAction: { type: OptionType.SELECT, description: "Action on double-click (your messages)", options: ACTION_OPTS, default: "EDIT" },
    doubleClickOthersAction: { type: OptionType.SELECT, description: "Action on double-click (others' messages)", options: ACTION_OPTS, default: "REPLY" },
    doubleClickModifier: { type: OptionType.SELECT, description: "Modifier required for double-click action", options: MODIFIER_OPTS, default: "NONE" },
    tripleClickAction: { type: OptionType.SELECT, description: "Action on triple-click", options: ACTION_OPTS, default: "REACT" },
    tripleClickModifier: { type: OptionType.SELECT, description: "Modifier required for triple-click action", options: MODIFIER_OPTS, default: "NONE" },
    reactEmoji: {
        type: OptionType.COMPONENT,
        description: "Emoji to use for react actions.",
        render(): Equicord.UiNode {
            return {
                type: "input",
                id: "mca-emoji",
                value: storage.get<string>("reactEmoji", "💀"),
                placeholder: "💀",
                action: "set-emoji",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-emoji" && typeof value === "string") storage.set("reactEmoji", value.trim() || "💀");
        },
    },
    addAdditionalReacts: { type: OptionType.BOOLEAN, description: "Also add additional configured reaction emojis", default: false },
    additionalReactEmojis: {
        type: OptionType.COMPONENT,
        description: "Additional emojis to add when using React action",
        hidden: true,
        render(): Equicord.UiNode {
            return {
                type: "input",
                id: "mca-extra",
                value: storage.get<string>("additionalReactEmojis", ""),
                placeholder: "🔥, 👍",
                action: "set-extra",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-extra" && typeof value === "string") storage.set("additionalReactEmojis", value);
        },
    },
    disableInDms: { type: OptionType.BOOLEAN, description: "Disable all click actions in direct messages", default: false },
    disableInSystemDms: { type: OptionType.BOOLEAN, description: "Disable all click actions in system DMs", default: true },
    clickTimeout: { type: OptionType.NUMBER, description: "Timeout to distinguish double/triple clicks (ms)", default: 300 },
    doubleClickHoldThreshold: { type: OptionType.NUMBER, description: "Max hold time for double-click actions (ms). Holding longer allows text selection", default: 150 },
    deferDoubleClickForTriple: { type: OptionType.BOOLEAN, description: "Delay double-click to allow triple-click actions (disables triple-click when off)", default: false },
    selectionHoldTimeout: { type: OptionType.NUMBER, description: "Timeout to allow text selection (ms)", default: 300 },
    quoteWithReply: { type: OptionType.BOOLEAN, description: "When quoting, also reply to the message", default: true },
    useSelectionForQuote: { type: OptionType.BOOLEAN, description: "When quoting, use selected text if available", default: false },
});

definePlugin({
    name: "MessageClickActions",
    description: "Customize click actions on messages.",
    tags: ["Chat", "Shortcuts"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Key", id: "1230319937155760131" },
        { name: "ZcraftElite", id: "926788037785047050" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,
});
