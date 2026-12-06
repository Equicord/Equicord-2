const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

const settings = definePluginSettings({
    notificationVolume: {
        type: OptionType.SLIDER,
        description: "Notification volume",
        markers: [0, 25, 50, 75, 100],
        default: 100,
    },
});

let unregister: (() => void) | null = null;

definePlugin({
    name: "NotificationVolume",
    description: "Save your ears and set a separate volume for notifications and in-app sounds",
    tags: ["Notifications", "Voice"],
    authors: [{ name: "philipbry", id: "554994003318276106" }],
    settings,

    start() {
        unregister = audio.registerProcessor("notification-volume", input => {
            const scale = Math.max(0, Math.min(2, (Number(settings.store.notificationVolume) || 0) / 100));
            return { volume: input.volume * scale };
        });
    },

    stop() {
        unregister?.();
        unregister = null;
    },
});
