import { isAlwaysOnTop, setAlwaysOnTop, showToast } from "@utils/native";
import { OptionType } from "@utils/types";

interface PinLabels {
    name: string;
    description: string;
    pin: string;
    unpin: string;
    busy: string;
}

const english: PinLabels = {
    name: "Always on Top",
    description: "Keep the Discord window with the sidebar chat above other windows",
    pin: "Keep Discord on Top",
    unpin: "Stop Keeping Discord on Top",
    busy: "Another plugin is already keeping Discord on top.",
};

// Keyed by Discord locale. A regional locale falls back to its language, then to English.
const catalogs: Record<string, PinLabels> = {
    de: {
        name: "Immer im Vordergrund",
        description: "Das Discord-Fenster mit dem Seitenleisten-Chat über anderen Fenstern halten",
        pin: "Discord im Vordergrund halten",
        unpin: "Discord nicht mehr im Vordergrund halten",
        busy: "Ein anderes Plugin hält Discord bereits im Vordergrund.",
    },
    es: {
        name: "Siempre visible",
        description: "Mantener la ventana de Discord con el chat lateral sobre las demás ventanas",
        pin: "Mantener Discord encima",
        unpin: "Dejar de mantener Discord encima",
        busy: "Otro plugin ya mantiene Discord encima.",
    },
    fr: {
        name: "Toujours au premier plan",
        description: "Garder la fenêtre Discord avec le chat latéral au-dessus des autres fenêtres",
        pin: "Garder Discord au premier plan",
        unpin: "Ne plus garder Discord au premier plan",
        busy: "Un autre plugin garde déjà Discord au premier plan.",
    },
    it: {
        name: "Sempre in primo piano",
        description: "Mantieni la finestra di Discord con la chat laterale sopra le altre finestre",
        pin: "Mantieni Discord in primo piano",
        unpin: "Non mantenere più Discord in primo piano",
        busy: "Un altro plugin mantiene già Discord in primo piano.",
    },
    nl: {
        name: "Altijd bovenaan",
        description: "Houd het Discord-venster met de zijbalkchat boven andere vensters",
        pin: "Discord bovenaan houden",
        unpin: "Discord niet meer bovenaan houden",
        busy: "Een andere plug-in houdt Discord al bovenaan.",
    },
    pl: {
        name: "Zawsze na wierzchu",
        description: "Utrzymuj okno Discorda z czatem bocznym nad innymi oknami",
        pin: "Utrzymuj Discorda na wierzchu",
        unpin: "Przestań utrzymywać Discorda na wierzchu",
        busy: "Inna wtyczka już utrzymuje Discorda na wierzchu.",
    },
    "pt-BR": {
        name: "Sempre no topo",
        description: "Manter a janela do Discord com o chat lateral acima das outras janelas",
        pin: "Manter o Discord no topo",
        unpin: "Parar de manter o Discord no topo",
        busy: "Outro plugin já está mantendo o Discord no topo.",
    },
    ru: {
        name: "Поверх других окон",
        description: "Держать окно Discord с боковым чатом поверх других окон",
        pin: "Держать Discord поверх окон",
        unpin: "Не держать Discord поверх окон",
        busy: "Другой плагин уже держит Discord поверх окон.",
    },
    uk: {
        name: "Поверх інших вікон",
        description: "Тримати вікно Discord із бічним чатом поверх інших вікон",
        pin: "Тримати Discord поверх вікон",
        unpin: "Не тримати Discord поверх вікон",
        busy: "Інший плагін уже тримає Discord поверх вікон.",
    },
    tr: {
        name: "Her zaman üstte",
        description: "Kenar çubuğu sohbetli Discord penceresini diğer pencerelerin üstünde tut",
        pin: "Discord'u üstte tut",
        unpin: "Discord'u üstte tutmayı bırak",
        busy: "Başka bir eklenti Discord'u zaten üstte tutuyor.",
    },
    ja: {
        name: "常に最前面に表示",
        description: "サイドバーチャットのあるDiscordウィンドウを他のウィンドウより前面に表示します",
        pin: "Discordを最前面に表示",
        unpin: "Discordの最前面表示を解除",
        busy: "別のプラグインがすでにDiscordを最前面に表示しています。",
    },
    ko: {
        name: "항상 위에 표시",
        description: "사이드바 채팅이 있는 Discord 창을 다른 창 위에 표시합니다",
        pin: "Discord를 항상 위에 표시",
        unpin: "Discord 항상 위에 표시 해제",
        busy: "다른 플러그인이 이미 Discord를 항상 위에 표시하고 있습니다.",
    },
    "zh-CN": {
        name: "窗口置顶",
        description: "让带有侧边栏聊天的 Discord 窗口保持在其他窗口之上",
        pin: "置顶 Discord",
        unpin: "取消置顶 Discord",
        busy: "另一个插件已在置顶 Discord。",
    },
    "zh-TW": {
        name: "視窗置頂",
        description: "讓帶有側邊欄聊天的 Discord 視窗保持在其他視窗之上",
        pin: "置頂 Discord",
        unpin: "取消置頂 Discord",
        busy: "另一個外掛程式已在置頂 Discord。",
    },
};

function labels(): PinLabels {
    const locale = equicord.userSettings.getSetting<string>("localization", "locale") ?? "en-US";
    return catalogs[locale] ?? catalogs[locale.split("-")[0]] ?? english;
}

let running = false;
let pinned = false;

function apply(enabled: boolean) {
    if (!running || !setAlwaysOnTop) return;
    try {
        setAlwaysOnTop(enabled);
        pinned = enabled;
    } catch {
        pinned = false;
        if (enabled) showToast?.(labels().busy, "warning");
    }
}

export const pinSettings = {
    alwaysOnTop: {
        type: OptionType.BOOLEAN,
        get displayName() { return labels().name; },
        get description() { return labels().description; },
        default: false,
        hidden: () => !setAlwaysOnTop,
        onChange: (value: boolean) => apply(value),
    },
};

/** Toolbox entry that flips the saved setting, which applies it through `onChange`. */
export function pinActions(store: { alwaysOnTop: boolean; }) {
    if (!setAlwaysOnTop) return {};
    const on = pinned && (isAlwaysOnTop?.() ?? true);
    return { [on ? labels().unpin : labels().pin]: () => { store.alwaysOnTop = !on; } };
}

export function startPin(enabled: boolean) {
    running = true;
    if (enabled) apply(true);
}

export function stopPin() {
    if (pinned) apply(false);
    running = false;
    pinned = false;
}
