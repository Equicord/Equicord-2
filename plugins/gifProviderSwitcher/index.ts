const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const PROVIDER_KEY = "provider";

const settings = definePluginSettings({
    provider: {
        type: OptionType.COMPONENT,
        description: "Select GIF search provider",
        render(): Equicord.UiNode {
            const current = storage.get<string>(PROVIDER_KEY, "tenor");
            return {
                type: "select",
                id: "gif-provider-select",
                value: current,
                options: [
                    { label: "Tenor", value: "tenor" },
                    { label: "Giphy", value: "giphy" },
                    { label: "Klipy", value: "klipy" },
                ],
                action: "set-provider",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-provider" && value) {
                storage.set(PROVIDER_KEY, value);
            }
        },
    },
});

definePlugin({
    name: "GifProviderSwitcher",
    description: "Allows you to use Tenor or Giphy GIF search instead of Klipy",
    tags: ["Media", "Chat", "Emotes"],
    authors: [
        { name: "Lunascape", id: "383365021415243776" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,
});
