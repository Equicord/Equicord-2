const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    buddy: {
        description: "Pick a cursor buddy",
        type: OptionType.SELECT,
        options: [
            { label: "Oneko", value: "oneko", default: true },
            { label: "Fatass Horse", value: "fathorse" },
        ],
    },
    speed: {
        description: "Speed of your buddy",
        type: OptionType.NUMBER,
        default: 10,
    },
    fps: {
        description: "Framerate of your buddy",
        type: OptionType.NUMBER,
        default: 24,
    },
    onekoSection: {
        type: OptionType.COMPONENT,
        description: "Oneko settings section",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Oneko" };
        },
    },
    onekoColorSettings: {
        type: OptionType.COMPONENT,
        description: "Oneko fur and outline colors",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                children: [
                    {
                        type: "input",
                        id: "oneko-fur",
                        value: settings.store.furColor,
                        placeholder: "#FFFFFF",
                        action: "set-fur",
                    },
                    {
                        type: "input",
                        id: "oneko-outline",
                        value: settings.store.outlineColor,
                        placeholder: "#000000",
                        action: "set-outline",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-fur" && typeof value === "string") settings.store.furColor = value.trim() || "#FFFFFF";
            if (action === "set-outline" && typeof value === "string") settings.store.outlineColor = value.trim() || "#000000";
        },
    },
    furColor: {
        description: "Fur hex color for Oneko",
        type: OptionType.STRING,
        default: "#FFFFFF",
        hidden: true,
    },
    outlineColor: {
        description: "Outline hex color for Oneko",
        type: OptionType.STRING,
        default: "#000000",
        hidden: true,
    },
    fathorseSection: {
        type: OptionType.COMPONENT,
        description: "Fatass Horse settings section",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Fatass Horse" };
        },
    },
    size: {
        description: "Size of the fatass horse",
        type: OptionType.NUMBER,
        default: 120,
    },
    fade: {
        description: "If the horse should fade when the cursor is near",
        type: OptionType.BOOLEAN,
        default: true,
    },
    freeroam: {
        description: "If the horse should roam freely when idle",
        type: OptionType.BOOLEAN,
        default: true,
    },
    shake: {
        description: "If the horse should shake the window when it's walking",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

definePlugin({
    name: "CursorBuddy",
    description: "Adds a sprite that follows your cursor.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "adryd", id: "0" },
        { name: "Nexpid", id: "853550207039832084" },
        { name: "ZcraftElite", id: "926788037785047050" },
    ],
    settings,
});
