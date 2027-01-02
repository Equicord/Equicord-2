// Localized copy for the native hidden-message bars. The loader draws the bars, the
// plugin supplies the words. English is the fallback for any locale without a catalog.

export interface HiddenLabels {
    clickToReveal: string;
    hoverToReveal: string;
    showMessage: string;
    blockedMessage: string;
    mediaHidden: string;
    mediaHiddenBody: string;
    showMedia: string;
}

const KEYS = [
    "clickToReveal", "hoverToReveal", "showMessage", "blockedMessage", "mediaHidden", "mediaHiddenBody", "showMedia",
] as const;

const EN: string[] = [
    "Click to reveal message", "Hover to reveal message", "Show message", "1 blocked message",
    "Media Hidden", "Attachments and embeds hidden locally by HideMedia.", "Click to show hidden media",
];

// Order matches KEYS.
const CATALOGS: Record<string, string[]> = {
    bg: ["Щракнете, за да покажете съобщението", "Задръжте курсора, за да покажете съобщението", "Показване на съобщението", "1 блокирано съобщение", "Медията е скрита", "Прикачените файлове и вграждания са скрити локално от HideMedia.", "Щракнете, за да покажете скритата медия"],
    cs: ["Kliknutím zobrazíte zprávu", "Najetím myši zobrazíte zprávu", "Zobrazit zprávu", "1 blokovaná zpráva", "Média skryta", "Přílohy a vložený obsah jsou lokálně skryty pomocí HideMedia.", "Kliknutím zobrazíte skrytá média"],
    da: ["Klik for at vise beskeden", "Hold musen over for at vise beskeden", "Vis besked", "1 blokeret besked", "Medier skjult", "Vedhæftede filer og indlejringer er skjult lokalt af HideMedia.", "Klik for at vise skjulte medier"],
    de: ["Klicken, um die Nachricht anzuzeigen", "Darüberfahren, um die Nachricht anzuzeigen", "Nachricht anzeigen", "1 blockierte Nachricht", "Medien ausgeblendet", "Anhänge und Einbettungen wurden lokal von HideMedia ausgeblendet.", "Klicken, um ausgeblendete Medien anzuzeigen"],
    el: ["Κάντε κλικ για εμφάνιση του μηνύματος", "Τοποθετήστε τον δείκτη για εμφάνιση του μηνύματος", "Εμφάνιση μηνύματος", "1 αποκλεισμένο μήνυμα", "Τα μέσα είναι κρυφά", "Τα συνημμένα και οι ενσωματώσεις είναι κρυμμένα τοπικά από το HideMedia.", "Κάντε κλικ για εμφάνιση των κρυφών μέσων"],
    es: ["Haz clic para mostrar el mensaje", "Pasa el cursor para mostrar el mensaje", "Mostrar mensaje", "1 mensaje bloqueado", "Contenido multimedia oculto", "HideMedia ha ocultado localmente los archivos adjuntos y los elementos incrustados.", "Haz clic para mostrar el contenido multimedia oculto"],
    fi: ["Napsauta näyttääksesi viestin", "Vie hiiri päälle näyttääksesi viestin", "Näytä viesti", "1 estetty viesti", "Media piilotettu", "HideMedia piilotti liitteet ja upotukset paikallisesti.", "Napsauta näyttääksesi piilotetun median"],
    fr: ["Cliquez pour afficher le message", "Survolez pour afficher le message", "Afficher le message", "1 message bloqué", "Média masqué", "Les pièces jointes et intégrations sont masquées localement par HideMedia.", "Cliquez pour afficher le média masqué"],
    hi: ["संदेश दिखाने के लिए क्लिक करें", "संदेश दिखाने के लिए कर्सर ले जाएँ", "संदेश दिखाएँ", "1 अवरुद्ध संदेश", "मीडिया छिपा है", "HideMedia ने अटैचमेंट और एम्बेड स्थानीय रूप से छिपा दिए हैं।", "छिपा मीडिया दिखाने के लिए क्लिक करें"],
    hr: ["Kliknite za prikaz poruke", "Zadržite pokazivač za prikaz poruke", "Prikaži poruku", "1 blokirana poruka", "Medij skriven", "HideMedia je lokalno sakrio privitke i ugrađene sadržaje.", "Kliknite za prikaz skrivenog medija"],
    hu: ["Kattints az üzenet megjelenítéséhez", "Vidd fölé az egeret az üzenet megjelenítéséhez", "Üzenet megjelenítése", "1 letiltott üzenet", "Média elrejtve", "A HideMedia helyben elrejtette a mellékleteket és a beágyazásokat.", "Kattints az elrejtett média megjelenítéséhez"],
    it: ["Fai clic per mostrare il messaggio", "Passa il mouse per mostrare il messaggio", "Mostra messaggio", "1 messaggio bloccato", "Contenuti multimediali nascosti", "Allegati e incorporamenti nascosti localmente da HideMedia.", "Fai clic per mostrare i contenuti multimediali nascosti"],
    ja: ["クリックしてメッセージを表示", "カーソルを合わせてメッセージを表示", "メッセージを表示", "ブロックされたメッセージ 1 件", "メディアを非表示にしました", "添付ファイルと埋め込みは HideMedia によりローカルで非表示になっています。", "クリックして非表示のメディアを表示"],
    ko: ["클릭하여 메시지 표시", "마우스를 올려 메시지 표시", "메시지 표시", "차단된 메시지 1개", "미디어 숨김", "HideMedia가 첨부 파일과 임베드를 로컬에서 숨겼습니다.", "클릭하여 숨긴 미디어 표시"],
    lt: ["Spustelėkite, kad parodytumėte žinutę", "Užveskite žymeklį, kad parodytumėte žinutę", "Rodyti žinutę", "1 užblokuota žinutė", "Medija paslėpta", "HideMedia vietoje paslėpė priedus ir įterpinius.", "Spustelėkite, kad parodytumėte paslėptą mediją"],
    nl: ["Klik om het bericht te tonen", "Beweeg eroverheen om het bericht te tonen", "Bericht tonen", "1 geblokkeerd bericht", "Media verborgen", "Bijlagen en insluitingen zijn lokaal verborgen door HideMedia.", "Klik om verborgen media te tonen"],
    no: ["Klikk for å vise meldingen", "Hold musepekeren over for å vise meldingen", "Vis melding", "1 blokkert melding", "Medier skjult", "Vedlegg og innbygginger er skjult lokalt av HideMedia.", "Klikk for å vise skjulte medier"],
    pl: ["Kliknij, aby pokazać wiadomość", "Najedź kursorem, aby pokazać wiadomość", "Pokaż wiadomość", "1 zablokowana wiadomość", "Multimedia ukryte", "Załączniki i osadzone treści zostały lokalnie ukryte przez HideMedia.", "Kliknij, aby pokazać ukryte multimedia"],
    "pt-BR": ["Clique para mostrar a mensagem", "Passe o mouse para mostrar a mensagem", "Mostrar mensagem", "1 mensagem bloqueada", "Mídia oculta", "Anexos e incorporações ocultados localmente pelo HideMedia.", "Clique para mostrar a mídia oculta"],
    ro: ["Faceți clic pentru a afișa mesajul", "Treceți cursorul pentru a afișa mesajul", "Afișează mesajul", "1 mesaj blocat", "Media ascunsă", "Atașamentele și încorporările sunt ascunse local de HideMedia.", "Faceți clic pentru a afișa media ascunsă"],
    ru: ["Нажмите, чтобы показать сообщение", "Наведите курсор, чтобы показать сообщение", "Показать сообщение", "1 заблокированное сообщение", "Медиа скрыто", "Вложения и встроенный контент скрыты локально плагином HideMedia.", "Нажмите, чтобы показать скрытое медиа"],
    "sv-SE": ["Klicka för att visa meddelandet", "Håll muspekaren över för att visa meddelandet", "Visa meddelande", "1 blockerat meddelande", "Media dolt", "Bilagor och inbäddningar har dolts lokalt av HideMedia.", "Klicka för att visa dold media"],
    th: ["คลิกเพื่อแสดงข้อความ", "วางเมาส์เพื่อแสดงข้อความ", "แสดงข้อความ", "ข้อความที่บล็อก 1 รายการ", "ซ่อนสื่อแล้ว", "HideMedia ซ่อนไฟล์แนบและส่วนฝังไว้ในเครื่อง", "คลิกเพื่อแสดงสื่อที่ซ่อนอยู่"],
    tr: ["İletiyi göstermek için tıkla", "İletiyi göstermek için üzerine gel", "İletiyi göster", "1 engellenen ileti", "Medya gizlendi", "Ekler ve gömülü içerikler HideMedia tarafından yerel olarak gizlendi.", "Gizli medyayı göstermek için tıkla"],
    uk: ["Натисніть, щоб показати повідомлення", "Наведіть курсор, щоб показати повідомлення", "Показати повідомлення", "1 заблоковане повідомлення", "Медіа приховано", "Вкладення та вбудований вміст приховано локально плагіном HideMedia.", "Натисніть, щоб показати приховане медіа"],
    vi: ["Nhấp để hiện tin nhắn", "Di chuột để hiện tin nhắn", "Hiện tin nhắn", "1 tin nhắn bị chặn", "Đã ẩn phương tiện", "Tệp đính kèm và nội dung nhúng đã bị HideMedia ẩn cục bộ.", "Nhấp để hiện phương tiện đã ẩn"],
    "zh-CN": ["点击显示消息", "悬停以显示消息", "显示消息", "1 条已屏蔽的消息", "媒体已隐藏", "HideMedia 已在本地隐藏附件和嵌入内容。", "点击显示已隐藏的媒体"],
    "zh-TW": ["按一下以顯示訊息", "停留以顯示訊息", "顯示訊息", "1 則已封鎖的訊息", "媒體已隱藏", "HideMedia 已在本機隱藏附件與嵌入內容。", "按一下以顯示已隱藏的媒體"],
};

export function hiddenLabelsFor(locale: string): HiddenLabels {
    const words = CATALOGS[locale] ?? CATALOGS[locale.split("-")[0]] ?? EN;
    return Object.fromEntries(KEYS.map((key, index) => [key, words[index] || EN[index]])) as unknown as HiddenLabels;
}

/** Labels in the selected Discord language. Read on every use so a language change applies to the next row. */
export function hiddenLabels(): HiddenLabels {
    return hiddenLabelsFor(equicord.userSettings.getSetting<string>("localization", "locale") ?? "en-US");
}
