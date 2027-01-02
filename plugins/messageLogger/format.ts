import { ChannelStore, UserStore } from "@api/Stores";
import type { DiffPart } from "./diff";

// Mentions need names the loader cannot look up. Swap the ids for names and
// leave the rest of the source to the native markdown parser, which also keeps
// the stored text and the clipboard content untouched.
function resolveMarkup(text: string): string {
    return text.replace(/<(@&|@!?|#)(\d+)>/g, (_, sigil: string, id: string) => {
        const name = sigil === "#" ? ChannelStore.getChannel(id)?.name
            : sigil === "@&" ? "role"
            : UserStore.getUser(id)?.username;
        return "<" + (sigil === "@&" ? "@" : sigil[0]) + (name ?? id).replace(/[<>]/g, "") + ">";
    });
}

// Edit lines on a native row take plain text, so only the mentions change.
export function spans(part: DiffPart): DiffPart[] {
    return [{ ...part, text: resolveMarkup(part.text) }];
}

export function messageBody(text: string, color = "theme:text-default", size = 14, revealSpoilers = false): Extract<Equicord.UiNode, { type: "markdown" }> {
    return { type: "markdown", text: resolveMarkup(text), size, color, revealSpoilers };
}
