const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const settings = definePluginSettings({
    addFreakyEnding: {
        type: OptionType.BOOLEAN,
        description: "Add 👅 or ❤️ at the end",
        default: false,
    },
    uwuEveryMessage: {
        description: "Make every single message uwuified",
        type: OptionType.BOOLEAN,
        default: false,
    },
    uwuEverything: {
        description: "Makes *all* text uwuified - really bad idea",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const charMap: Record<string, string> = {
    q: "𝓺", w: "𝔀", e: "𝓮", r: "𝓻", t: "𝓽", y: "𝔂", u: "𝓾", i: "𝓲", o: "𝓸", p: "𝓹",
    a: "𝓪", s: "𝓼", d: "𝓭", f: "𝓯", g: "𝓰", h: "𝓱", j: "𝓳", k: "𝓴", l: "𝓵", z: "𝔃",
    x: "𝔁", c: "𝓬", v: "𝓿", b: "𝓫", n: "𝓷", m: "𝓶", Q: "𝓠", W: "𝓦", E: "𝓔", R: "𝓡",
    T: "𝓣", Y: "𝓨", U: "𝓤", I: "𝓘", O: "𝓞", P: "𝓟", A: "𝓐", S: "𝓢", D: "𝓓", F: "𝓕",
    G: "𝓖", H: "𝓗", J: "𝓙", K: "𝓚", L: "𝓛", Z: "𝓩", X: "𝓧", C: "𝓒", V: "𝓥", B: "𝓑",
    N: "𝓝", M: "𝓜",
};

const morseMap: Record<string, string> = {
    A: ".-", B: "-...", C: "-.-.", D: "-..", E: ".", F: "..-.",
    G: "--.", H: "....", I: "..", J: ".---", K: "-.-", L: ".-..",
    M: "--", N: "-.", O: "---", P: ".--.", Q: "--.-", R: ".-.",
    S: "...", T: "-", U: "..-", V: "...-", W: ".--", X: "-..-",
    Y: "-.--", Z: "--..",
    "0": "-----", "1": ".----", "2": "..---", "3": "...--", "4": "....-",
    "5": ".....", "6": "-....", "7": "--...", "8": "---..", "9": "----.",
    " ": "/",
};
const reverseMorse: Record<string, string> = Object.fromEntries(Object.entries(morseMap).map(([k, v]) => [v, k]));

const endings = [
    "rawr x3", "OwO", "UwU", "o.O", "-.-", ">w<", "(⑅˘꒳˘)", "(ꈍᴗꈍ)", "(˘ω˘)", "(U ᵕ U❁)",
    "σωσ", "òωó", "(///ˬ///✿)", "(U ﹏ U)", "( ͡o ω ͡o )", "ʘwʘ", ":3", ":3", ":3", "XD",
    "nyaa~~", "mya", ">_<", "😳", "🥺", "😳😳😳", "rawr", "^^", "^^;;", "(ˆ ﻌ ˆ)♡",
    "^•ﻌ•^", "/(^•ω•^)", "(✿oωo)",
];

const uwuReplacements: [string, string][] = [
    ["small", "smol"], ["cute", "kawaii"], ["fluff", "floof"], ["love", "luv"],
    ["stupid", "baka"], ["what", "nani"], ["meow", "nya"], ["hello", "hewwo"],
];

const kaomoji: Record<string, string> = {
    lenny: "( ͡° ͜ʖ ͡°)",
    dissatisfaction: "＞﹏＜",
    smug: "ಠ_ಠ",
    happy: "ヽ(´▽`)/",
    crying: "ಥ_ಥ",
    angry: "ヽ(｀Д´)ﾉ",
    anger: "ヽ(ｏ`皿′ｏ)ﾉ",
    joy: "<(￣︶￣)>",
    blush: "૮ ˶ᵔ ᵕ ᵔ˶ ა",
    confused: "(•ิ_•ิ)?",
    sleeping: "(ᴗ_ᴗ)",
    laughing: "o(≧▽≦)o",
    giving: "(ﾉ◕ヮ◕)ﾉ*:･ﾟ✧",
    peace: "✌(◕‿-)✌",
    ending1: "Ꮺ ָ࣪ ۰ ͙⊹",
    uwu: "(>⩊<)",
    comfy: "(─‿‿─)♡",
    shrug: "¯\\_(ツ)_/¯",
};

let selfId: string | null = null;

function mock(input: string): string {
    let out = "";
    for (let i = 0; i < input.length; i++) {
        out += i % 2 ? input[i].toUpperCase() : input[i].toLowerCase();
    }
    return out;
}

function makeFreaky(text: string): string {
    let out = (text.trim() || "freaky").split("").map(c => charMap[c] || c).join("");
    if (settings.store.addFreakyEnding) out += Math.random() < 0.25 ? " 👅" : " ❤️";
    return out;
}

function isMorse(text: string): boolean {
    return /^[.\-/ ]+$/.test(text);
}

function toMorse(text: string): string {
    return text.toUpperCase().split("").map(ch => morseMap[ch] ?? "").join(" ");
}

function fromMorse(text: string): string {
    const raw = text.split(" ").map(code => reverseMorse[code] ?? "").join("").toLowerCase();
    return raw.charAt(0).toUpperCase() + raw.slice(1);
}

function uwuify(message: string): string {
    const words = message.match(/\S+|\s+/g);
    if (!words) return "";
    let answer = "";
    for (const w of words) {
        if (w.split("").every(ch => ch === w[0]) || w.startsWith("https://")) {
            answer += w;
            continue;
        }
        let replaced = false;
        let next = w;
        for (const [from, to] of uwuReplacements) {
            const re = new RegExp(`\\b${from}\\b`, "gi");
            if (re.test(next)) {
                next = next.replace(re, to);
                replaced = true;
            }
        }
        answer += replaced ? next : w.replace(/n(?=[aeo])/g, "ny").replace(/l|r/g, "w");
    }
    return `${answer} ${endings[Math.floor(Math.random() * endings.length)]}`;
}

definePlugin({
    name: "MoreCommands",
    description: "Adds various fun and useful commands",
    authors: [
        { name: "ArjixWasTaken", id: "674710789138939916" },
        { name: "Amy", id: "603229858612510720" },
        { name: "Samu", id: "702973430449832038" },
        { name: "zyqunix", id: "1201415921802170388" },
        { name: "Shady Goat", id: "376079696489742338" },
        { name: "thororen", id: "848339671629299742" },
        { name: "Korbo", id: "455856406420258827" },
        { name: "verticalsync.", id: "1280505961546649633" },
        { name: "Samwich", id: "976176454511509554" },
        { name: "Fafa", id: "428188716641812481" },
        { name: "Jacob.Tm", id: "302872992097107991" },
        { name: "voidbbg", id: "117126234588184582" },
    ],
    tags: ["Commands", "Fun", "Shortcuts"],
    settings,

    stop() {
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
    },

    onBeforeMessageSend(_channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;

        if (raw.startsWith("/")) {
            const m = raw.match(/^\/([a-z0-9-]+)(?:\s+([\s\S]*))?$/i);
            if (m) {
                const cmd = m[1].toLowerCase();
                const arg = (m[2] ?? "").trim();

                if (cmd in kaomoji) {
                    message.content = arg ? `${arg} ${kaomoji[cmd]}` : kaomoji[cmd];
                    return;
                }
                if (cmd === "mock" && arg) {
                    message.content = mock(arg);
                    return;
                }
                if (cmd === "uwuify" && arg) {
                    message.content = uwuify(arg);
                    return;
                }
                if (cmd === "freaky") {
                    message.content = makeFreaky(arg);
                    return;
                }
                if (cmd === "morse" && arg) {
                    message.content = isMorse(arg) ? fromMorse(arg) : toMorse(arg);
                    return;
                }
                if (cmd === "slap" && arg) {
                    const actor = selfId ? `<@${selfId}>` : "Someone";
                    message.content = `${actor} slaps ${arg} around a bit with a large trout`;
                    return;
                }
                if (cmd === "choose" && arg) {
                    const choices = arg.split(",").map(s => s.trim()).filter(Boolean);
                    if (choices.length > 0) {
                        message.content = `I choose: ${choices[Math.floor(Math.random() * choices.length)]}`;
                        return;
                    }
                }
                if (cmd === "rolldice") {
                    const sides = Math.max(2, parseInt(arg || "6", 10) || 6);
                    message.content = `You rolled a ${Math.floor(Math.random() * sides) + 1}!`;
                    return;
                }
                if (cmd === "flipcoin") {
                    message.content = `The coin landed on: ${Math.random() < 0.5 ? "Heads" : "Tails"}`;
                    return;
                }
                if (cmd === "ask" && arg) {
                    const answers = ["Yes", "No", "Maybe", "Ask again later", "Definitely not", "It is certain"];
                    message.content = `${arg} - ${answers[Math.floor(Math.random() * answers.length)]}`;
                    return;
                }
                if (cmd === "randomnumber") {
                    const [a, b] = arg.split(/\s+/).map(n => parseInt(n, 10));
                    const min = Number.isFinite(a) ? a : 0;
                    const max = Number.isFinite(b) ? b : 100;
                    const lo = Math.min(min, max);
                    const hi = Math.max(min, max);
                    message.content = `Random number between ${lo} and ${hi}: ${Math.floor(Math.random() * (hi - lo + 1)) + lo}`;
                    return;
                }
                if (cmd === "gettime") {
                    message.content = `> **Current Time**: ${new Date().toLocaleString()}`;
                    return;
                }
                if (cmd === "ping") {
                    native.showToast?.("Pong!");
                    return { cancel: true };
                }
                if (cmd === "wordcount" && arg) {
                    const count = arg.split(/\s+/).filter(Boolean).length;
                    native.showToast?.(`The message contains ${count} words.`);
                    return { cancel: true };
                }
                if (cmd === "echo") {
                    native.showToast?.(arg || "(empty)");
                    return { cancel: true };
                }
            }
        }

        if (settings.store.uwuEveryMessage) {
            message.content = uwuify(message.content);
        }
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (settings.store.uwuEveryMessage && message.content) {
            message.content = uwuify(message.content);
        }
    },
});
