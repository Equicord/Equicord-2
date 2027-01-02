const domains = {
    common: ["Send", "Choose File", "Uploading"],
    app: ["Send Voice Message", "Voice Message"],
};

const catalogs: Record<string, Record<string, string>> = {
    es: {
        "Noise Suppression": "Supresión de ruido",
        "Echo Cancellation": "Cancelación de eco",
        "Shortcut that starts Discord's voice message recorder in the open chat, or stops it to preview, for example Ctrl+Shift+R": "Atajo para iniciar la grabación de voz de Discord en el chat abierto o detenerla para escucharla, por ejemplo Ctrl+Mayús+R",
        "Send Voice Message": "Enviar mensaje de voz",
        "Voice Message": "Mensaje de voz",
        "Choose File": "Elegir archivo",
        Send: "Enviar",
        "Preview Link": "Escuchar enlace",
        "Send Link": "Enviar enlace",
        "Clipboard link: {0}": "Enlace del portapapeles: {0}",
        "Choose an Ogg Opus recording.": "Elige una grabación Ogg Opus.",
        "Only HTTPS audio links can be previewed.": "Solo se pueden escuchar enlaces de audio HTTPS.",
        "Playing audio preview.": "Reproduciendo vista previa de audio.",
        "Audio link sent to {0}.": "Enlace de audio enviado a {0}.",
        "Could not send the audio link.": "No se pudo enviar el enlace de audio.",
        "Choose a complete Ogg Opus file up to 32 MiB.": "Elige un archivo Ogg Opus completo de hasta 32 MiB.",
        "You can no longer send voice messages in this channel.": "Ya no puedes enviar mensajes de voz en este canal.",
        "Voice message analysis requires FFmpeg.": "Se necesita FFmpeg para analizar el mensaje de voz.",
        Analyzing: "Analizando",
        Uploading: "Subiendo",
        "Could not analyze the recording. Try again or choose another file.": "No se pudo analizar la grabación. Inténtalo de nuevo o elige otro archivo.",
        "Could not send the voice message.": "No se pudo enviar el mensaje de voz.",
    },
};

let locale: string | undefined;
let native: Record<string, string> = {};
let custom: Record<string, string> = {};

export function refreshLocale() {
    const next = equicord.userSettings.getSetting<string>("localization", "locale") ?? "en-US";
    if (locale === next) return;
    locale = next;
    native = equicord.userSettings.nativeLabels(domains);
    custom = catalogs[next] ?? catalogs[next.split("-")[0]] ?? {};
}

export function t(source: string, value?: string): string {
    const translated = native[source] ?? custom[source] ?? source;
    return value === undefined ? translated : translated.replace("{0}", () => value);
}
