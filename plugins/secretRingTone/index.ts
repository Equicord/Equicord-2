const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

const REGULAR_RINGTONE_RE = /(^|\/)call_ringing(\.[a-z0-9]+(?:[?#].*)?)?$/i;

let unregisterProcessor: (() => void) | null = null;

function pickSecretRingtone(): string {
    if (settings.store.onlySnow) return "call_ringing_snow_halation";
    return Math.random() < 0.5 ? "call_ringing_beat" : "call_ringing_snow_halation";
}

function rewriteRingtone(input: { url: string; volume: number; speed: number; }) {
    if (!REGULAR_RINGTONE_RE.test(input.url)) return;
    const replacement = pickSecretRingtone();
    return { url: input.url.replace(REGULAR_RINGTONE_RE, (_m, prefix: string, ext?: string) => `${prefix}${replacement}${ext ?? ""}`) };
}

const settings = definePluginSettings({
    onlySnow: {
        type: OptionType.BOOLEAN,
        description: "Only play the Snow Halation Theme",
        default: false,
        restartNeeded: true,
    },
});

definePlugin({
    name: "SecretRingToneEnabler",
    description: "Always play the secret version of the discord ringtone (except during special ringtone events)",
    tags: ["Notifications", "Fun"],
    authors: [
        { name: "Andrew-DLO", id: "434135504792059917" },
        { name: "Fiery", id: "890228870559698955" },
        { name: "RamziAH", id: "1279957227612147747" },
    ],
    settings,

    start() {
        unregisterProcessor = audio.registerProcessor("secret-ringtone", rewriteRingtone);
    },

    stop() {
        unregisterProcessor?.();
        unregisterProcessor = null;
        audio.clearRules();
    },
});
