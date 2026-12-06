const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    toolbarDevMenu: {
        type: OptionType.BOOLEAN,
        description: "Change the Help (?) toolbar button (top right in chat) to Discord's developer menu",
        default: false,
        restartNeeded: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "Experiments",
    description: "Enable Access to Experiments & other dev-only features in Discord!",
    tags: ["Developers", "Utility"],
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "V", id: "343383572805058560" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "BanTheNons", id: "460478012794863637" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    start() {
        if (settings.store.toolbarDevMenu) {
            removeSlot = ui.headerBar.add("experiments-dev-menu", { label: "Developer Menu" });
        }
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data?.user || typeof data.user !== "object") return;
            const flags = Number(data.user.flags ?? 0);
            if ((flags & 1) === 0) {
                data.user.flags = flags | 1;
                return data;
            }
        },
    },
});
