#!/usr/bin/env node
// Prepares the committed public-wiki dataset (Markdown corpus + manifest +
// span-annotated cases) from pinned Wikipedia revisions. Default mode fetches
// the pinned revisions and (re)generates the dataset; --validate checks the
// committed dataset offline. See datasets/public-wiki/README.md.

import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { pathToFileURL, fileURLToPath } from "node:url";

const USER_AGENT = "nqt-public-wiki-prep/1.0 (local development)";
const LICENSE = "CC BY-SA 4.0";
const DATASET_NAME = "public-wiki";

// ---------------------------------------------------------------------------
// Pinned article table. One row per corpus file; cs/en rows with the same
// topic slug cover the same subject so cross-language queries have a natural
// counterpart. `sections` selects a contiguous range of h2 sections (0 = lead,
// inclusive); null keeps the whole article. `paras` optionally caps the
// excerpt to a contiguous range of paragraph indices after the section filter.
// Revision ids are pinned so regeneration is deterministic.
// ---------------------------------------------------------------------------
export const ARTICLES = [
	{ file: "cs-vltva-01.md", lang: "cs", title: "Vltava", revid: 26448941, sections: [0, 2] },
	{ file: "cs-praha-01.md", lang: "cs", title: "Praha", revid: 26478298, sections: [0, 2], paras: [0, 35] },
	{ file: "cs-praha-02.md", lang: "cs", title: "Praha", revid: 26478298, sections: [14, 14] },
	{ file: "cs-capek-01.md", lang: "cs", title: "Karel Čapek", revid: 26473399, sections: [0, 0] },
	{ file: "cs-capek-02.md", lang: "cs", title: "Karel Čapek", revid: 26473399, sections: [4, 4] },
	{ file: "cs-univerzita-01.md", lang: "cs", title: "Univerzita Karlova", revid: 26410117, sections: [0, 1] },
	{ file: "cs-most-01.md", lang: "cs", title: "Karlův most", revid: 26345674, sections: [0, 2] },
	{ file: "cs-most-02.md", lang: "cs", title: "Karlův most", revid: 26345674, sections: [4, 4] },
	{ file: "cs-plzen-01.md", lang: "cs", title: "Plzeň", revid: 26464332, sections: [0, 2] },
	{ file: "cs-pivo-01.md", lang: "cs", title: "Pivo", revid: 26458071, sections: [0, 3] },
	{ file: "cs-sumava-01.md", lang: "cs", title: "Šumava", revid: 26250922, sections: [0, 0] },
	{ file: "cs-sumava-02.md", lang: "cs", title: "Šumava", revid: 26250922, sections: [3, 4] },
	{ file: "cs-smetana-01.md", lang: "cs", title: "Bedřich Smetana", revid: 26460628, sections: [2, 2] },
	{ file: "cs-vanoce-01.md", lang: "cs", title: "Vánoce", revid: 26469478, sections: [5, 5] },
	{ file: "cs-kava-01.md", lang: "cs", title: "Káva", revid: 26375190, sections: [3, 3] },
	{ file: "cs-kava-02.md", lang: "cs", title: "Káva", revid: 26375190, sections: [8, 8] },
	{ file: "cs-slunce-01.md", lang: "cs", title: "Slunce", revid: 26279024, sections: [0, 3] },
	{ file: "cs-slunce-02.md", lang: "cs", title: "Slunce", revid: 26279024, sections: [4, 4] },
	{ file: "cs-hrad-01.md", lang: "cs", title: "Pražský hrad", revid: 26271244, sections: [3, 3] },
	{ file: "en-vltava-01.md", lang: "en", title: "Vltava", revid: 1388963082, sections: [0, 2] },
	{ file: "en-vltava-02.md", lang: "en", title: "Vltava", revid: 1388963082, sections: [4, 5] },
	{ file: "en-prague-01.md", lang: "en", title: "Prague", revid: 1390578149, sections: [0, 2], paras: [0, 34] },
	{ file: "en-prague-02.md", lang: "en", title: "Prague", revid: 1390578149, sections: [13, 13] },
	{ file: "en-capek-01.md", lang: "en", title: "Karel Čapek", revid: 1391054483, sections: [1, 3] },
	{ file: "en-university-01.md", lang: "en", title: "Charles University", revid: 1388548481, sections: [0, 1] },
	{ file: "en-university-02.md", lang: "en", title: "Charles University", revid: 1388548481, sections: [3, 3] },
	{ file: "en-bridge-01.md", lang: "en", title: "Charles Bridge", revid: 1387182938, sections: [0, 1] },
	{ file: "en-bridge-02.md", lang: "en", title: "Charles Bridge", revid: 1387182938, sections: [2, 2] },
	{ file: "en-plzen-01.md", lang: "en", title: "Plzeň", revid: 1389806952, sections: [0, 3] },
	{ file: "en-plzen-02.md", lang: "en", title: "Plzeň", revid: 1389806952, sections: [8, 8] },
	{ file: "en-plzen-03.md", lang: "en", title: "Plzeň", revid: 1389806952, sections: [11, 11] },
	{ file: "en-beer-01.md", lang: "en", title: "Beer", revid: 1390401216, sections: [0, 3] },
	{ file: "en-forest-01.md", lang: "en", title: "Bohemian Forest", revid: 1388696855, sections: [0, 0] },
	{ file: "en-forest-02.md", lang: "en", title: "Bohemian Forest", revid: 1388696855, sections: [1, 2] },
	{ file: "en-smetana-01.md", lang: "en", title: "Bedřich Smetana", revid: 1388040570, sections: [2, 2] },
	{ file: "en-christmas-01.md", lang: "en", title: "Christmas", revid: 1390588504, sections: [3, 3] },
	{ file: "en-christmas-02.md", lang: "en", title: "Christmas", revid: 1390588504, sections: [0, 2] },
	{ file: "en-christmas-03.md", lang: "en", title: "Christmas", revid: 1390588504, sections: [4, 4], paras: [0, 14] },
	{ file: "en-coffee-01.md", lang: "en", title: "Coffee", revid: 1390042361, sections: [0, 2] },
	{ file: "en-coffee-02.md", lang: "en", title: "Coffee", revid: 1390042361, sections: [8, 8] },
	{ file: "en-sun-01.md", lang: "en", title: "Sun", revid: 1391256458, sections: [1, 3] },
	{ file: "en-sun-02.md", lang: "en", title: "Sun", revid: 1391256458, sections: [7, 7] },
	{ file: "en-castle-01.md", lang: "en", title: "Prague Castle", revid: 1389485263, sections: [0, 1] },
];

// ---------------------------------------------------------------------------
// Judgment cases. Spans are exact substrings of the corpus files and must
// occur exactly once (checked at generation and by --validate). An empty
// `relevant` array marks an explicitly unanswerable case. Grades: 3 directly
// answers, 2 strongly supporting, 1 partially relevant.
// ---------------------------------------------------------------------------
export const CASES = [
	// --- en-to-cs: English query, Czech corpus ---
	{ id: "longest-czech-river", slice: "en-to-cs", set: "calibration",
		query: { text: "Which is the longest river in Czechia and where does it rise?" },
		relevant: [{ source: "cs-vltva-01.md", text: "Vltava (německy Moldau) je s délkou 430,2 km nejdelší řekou na území Česka. Pramení na Šumavě, u obce Černý Kříž, soutokem Teplé Vltavy a Studené Vltavy." }] },
	{ id: "university-faculties-location", slice: "en-to-cs", set: "calibration",
		query: { text: "Where are the faculties of Charles University located?" },
		relevant: [{ source: "cs-univerzita-01.md", text: "Univerzita nesídlí v jednom kampusu, většina jejích součástí je umístěna v různých částech Prahy, pouze tři fakulty se nacházejí v jiných městech, a to Lékařská fakulta v Plzni, Lékařská fakulta v Hradci Králové a Farmaceutická fakulta v Hradci Králové." }] },
	{ id: "bridge-built-replace", slice: "en-to-cs", set: "calibration",
		query: { text: "Why did Prague build a new stone bridge in the 14th century?", require: ["1342"] },
		relevant: [{ source: "cs-most-01.md", text: "Karlův most nahradil předchozí Juditin most, stržený roku 1342 při jarním tání ledů." }] },
	{ id: "lager-water-plzen", slice: "en-to-cs", set: "calibration",
		query: { text: "Why is the water around Plzeň well suited for brewing pale lager?" },
		relevant: [{ source: "cs-pivo-01.md", text: "zatímco měkká voda v Plzeňském kraji je ideální pro vaření piva plzeňského typu (světlý ležák), jako je Prazdroj." }] },
	{ id: "christmas-eve-fish", slice: "en-to-cs", set: "calibration",
		query: { text: "What fish is traditionally served at Christmas Eve dinner in Bohemia?" },
		relevant: [{ source: "cs-vanoce-01.md", text: "K večeři, která v minulosti musela být postní, se podává ryba, obvykle kapr." }] },
	{ id: "metro-pass-price", slice: "en-to-cs", set: "calibration",
		query: { text: "How much does a monthly pass for the Prague metro cost?" },
		relevant: [] },
	{ id: "bridge-statues-count", slice: "en-to-cs", set: "held-out",
		query: { text: "How many statues stand on the Charles Bridge and from which century do they date?" },
		relevant: [{ source: "cs-most-01.md", text: "Od konce 17. století bylo na most postupně umístěno 30 převážně barokních soch a sousoší." }] },
	{ id: "sun-age", slice: "en-to-cs", set: "held-out",
		query: { text: "How old is the Sun?" },
		relevant: [{ source: "cs-slunce-01.md", text: "Slunce je staré přibližně 4,6 miliard let, což je řadí mezi hvězdy středního věku." }] },
	{ id: "ground-coffee-aroma", slice: "en-to-cs", set: "held-out",
		query: { text: "How long does ground coffee keep its aroma?" },
		relevant: [{ source: "cs-kava-02.md", text: "Při přípravě kávy je nejlépe umlít pouze tolik kávy, kolik se přímo spotřebuje – mletá káva si nedokáže dlouho držet své aroma. To se rychle ztrácí – asi do 30 minut po umletí." }] },
	{ id: "smetana-mavlast-deaf", slice: "en-to-cs", set: "held-out",
		query: { text: "Which symphonic cycle did Smetana compose after losing his hearing?" },
		relevant: [{ source: "cs-smetana-01.md", text: "Teprve po ohluchnutí, se značným odstupem od „švédského cyklu“, se vrátil k symfonické básni v cyklu čtyř, později šesti děl pod souborným názvem Má vlast." }] },

	// --- cs-to-en: Czech query, English corpus ---
	{ id: "prague-population", slice: "cs-to-en", set: "calibration",
		query: { text: "Kolik obyvatel žije v Praze?" },
		relevant: [{ source: "en-prague-01.md", text: "Located on the Vltava River, the city has a population of about 1.4 million, making it the twelfth-largest city in the European Union." }] },
	{ id: "bridge-construction-start", slice: "cs-to-en", set: "calibration",
		query: { text: "Kdy byla zahájena stavba Karlova mostu a kdo ji podporoval?" },
		relevant: [{ source: "en-bridge-01.md", text: "Its construction started in 1357 under the auspices of King Charles IV, and finished in the early 15th century." }] },
	{ id: "espresso-caffeine", slice: "cs-to-en", set: "calibration",
		query: { text: "Kolik kofeinu obsahuje espresso?", require: ["212 mg"] },
		relevant: [{ source: "en-coffee-02.md", text: "Restaurant-brewed espresso is 97.8% water and contains some dietary minerals, B vitamins, and 212 mg of caffeine per 100 ml." }] },
	{ id: "beer-ingredients", slice: "cs-to-en", set: "calibration",
		query: { text: "Ze čeho se vyrábí pivo?" },
		relevant: [{ source: "en-beer-01.md", text: "Beer is an alcoholic beverage produced by the brewing and fermentation of starches from cereal grain—most commonly malted barley, although wheat, maize, rice, and oats are also used." }] },
	{ id: "sumava-czech-peak", slice: "cs-to-en", set: "calibration",
		query: { text: "Jaká je nejvyšší hora české části Šumavy?" },
		relevant: [{ source: "en-forest-02.md", text: "On the Bohemian and Austrian side, the highest peak is the Plöckenstein or Plechý in Czech at 1,378 metres (4,521 ft)." }] },
	{ id: "pilsner-annual-output", slice: "cs-to-en", set: "calibration",
		query: { text: "Kolik hektolitrů piva vyprodukuje Prazdroj ročně?" },
		relevant: [] },
	{ id: "university-founding-pope", slice: "cs-to-en", set: "held-out",
		query: { text: "Kdy a kým byla založena Univerzita Karlova?" },
		relevant: [
			{ source: "en-university-01.md", grade: 3, text: "He requested his friend and ally, Pope Clement VI, to create the university. On 26 January 1347, the pope issued the bull establishing a university in Prague, modeled on the University of Paris, with all four faculties, including theology." },
			{ source: "en-university-01.md", grade: 2, text: "On 7 April 1348 Charles, the king of Bohemia, gave to the established university privileges and immunities from the secular power in a Golden Bull and on 14 January 1349 he repeated that as the king of the Romans." },
		] },
	{ id: "sun-eight-planets", slice: "cs-to-en", set: "held-out",
		query: { text: "Kolik planet obíhá Slunce a které?" },
		relevant: [{ source: "en-sun-02.md", text: "The Sun has eight known planets orbiting it. This includes four terrestrial planets (Mercury, Venus, Earth, and Mars), two gas giants (Jupiter and Saturn), and two ice giants (Uranus and Neptune)." }] },
	{ id: "castle-largest-ancient", slice: "cs-to-en", set: "held-out",
		query: { text: "Jak velký je Pražský hrad podle Guinnesovy knihy rekordů?" },
		relevant: [{ source: "en-castle-01.md", text: "According to the Guinness Book of Records, Prague Castle is the largest ancient castle in the world, occupying an area of almost 70,000 square metres (750,000 square feet), at about 570 metres (1,870 feet) in length and an average of about 130 metres (430 feet) wide." }] },
	{ id: "smetana-moldau-movement", slice: "cs-to-en", set: "held-out",
		query: { text: "Která věc z cyklu Má vlast je nejznámější a co popisuje?" },
		relevant: [{ source: "en-smetana-01.md", text: "Its Vltava (or \"The Moldau\" in German) movement, depicting the river that runs through Prague towards its junction with the Elbe, is Smetana's best-known and most internationally popular orchestral composition." }] },

	// --- mixed-language: Czech-English code-switching ---
	{ id: "robot-word-origin", slice: "mixed-language", set: "calibration",
		query: { text: "Who invented the word robot, tedy kdo vymyslel slovo robot?" },
		relevant: [
			{ source: "en-capek-01.md", grade: 3, text: "Karel Čapek introduced and made popular the frequently used international word robot, which first appeared in his play R.U.R. in 1920." },
			{ source: "en-capek-01.md", grade: 2, text: "While it is frequently thought that he was the originator of the word, he wrote a short letter in reference to an article in the Oxford English Dictionary etymology in which he named his brother, painter and writer Josef Čapek, as its actual inventor." },
		] },
	{ id: "president-residence", slice: "mixed-language", set: "calibration",
		query: { text: "Where does the Czech president live — kde sídlí prezident republiky?" },
		relevant: [{ source: "en-castle-01.md", text: "Prague Castle (Czech: Pražský hrad; [ˈpraʃskiː ˈɦrat]) is a castle complex in Prague, Czech Republic serving as the official residence and workplace of the president of the Czech Republic." }] },
	{ id: "christmas-dinner-customs", slice: "mixed-language", set: "calibration",
		query: { text: "Co se podává na štědrovečerní večeři — what does the traditional Christmas Eve dinner look like?", hints: ["rybí polévka"] },
		relevant: [{ source: "cs-vanoce-01.md", text: "Od druhé poloviny 20. století se tradiční večeře skládá z rybí polévky, bramborového salátu s kaprem, který se připravuje jako obalovaný a osmažený." }] },
	{ id: "oldest-university-north", slice: "mixed-language", set: "calibration",
		query: { text: "Která univerzita je nejstarší north of the Alps a východně od Paříže?" },
		relevant: [{ source: "cs-univerzita-01.md", text: "Univerzita Karlova je jednou z nejstarších evropských univerzit, konkrétně je nejstarší severně od Itálie a východně od Paříže." }] },
	{ id: "vltava-average-depth", slice: "mixed-language", set: "calibration",
		query: { text: "Jaká je průměrná hloubka Vltavy u Prahy — what is its average depth?" },
		relevant: [] },
	{ id: "sumava-highest-german", slice: "mixed-language", set: "held-out",
		query: { text: "Which peak is the highest of the Šumava range in Germany, a co je nejvyšší na české straně?" },
		relevant: [{ source: "cs-sumava-02.md", text: "Nejvyšší horou Šumavy je Velký Javor (Großer Arber) v Německu (1456 metrů), na české straně hranice je to Plechý (1378 metrů) ležící v geomorfologickém okrsku Plešská hornatina." }] },
	{ id: "sunlight-travel-time", slice: "mixed-language", set: "held-out",
		query: { text: "Jak dlouho putuje světlo ze Slunce na Zemi, how long does sunlight take to reach Earth?" },
		relevant: [{ source: "cs-slunce-01.md", text: "Světlo dorazí k Zemi přibližně za 8 minut (přičemž z druhé nejbližší hvězdy Proxima Centauri dosáhne světlo Zemi za 4,22 roku)." }] },
	{ id: "pilsner-born-plzen", slice: "mixed-language", set: "held-out",
		query: { text: "Jaký typ piva se poprvé uvařil in Plzeň in 1842?" },
		relevant: [{ source: "cs-plzen-01.md", text: "Na druhé straně krajské metropole jsou pak v jednom závodě situovány pivovary Plzeňský Prazdroj, ve kterém byla 5. října 1842 uvařena první várka plzeňského světlého spodně kvašeného ležáku a který dal vzniknout všem pivům typu Pils, Pilsner a Pilsener, a Gambrinus." }] },

	// --- en: English query, English corpus ---
	{ id: "bridge-statues-erected", slice: "en", set: "calibration",
		query: { text: "When were most of the Charles Bridge statues erected?", hints: ["Baroque"] },
		relevant: [{ source: "en-bridge-02.md", text: "The avenue of 30 mostly Baroque statues and statuaries situated on the balustrade forms a unique connection of artistic styles with the underlying Gothic bridge. Most sculptures were erected between 1683 and 1714." }] },
	{ id: "university-third-oldest", slice: "en", set: "calibration",
		query: { text: "Which universities are older than Charles University north of the Alps?", require: ["Oxford"] },
		relevant: [{ source: "en-university-01.md", text: "It is one of the oldest universities in the world in continuous operation, and the third oldest university north of the Alps (after the University of Oxford and University of Cambridge) and east of Paris." }] },
	{ id: "coffee-yemen-sufis", slice: "en", set: "calibration",
		query: { text: "Where and when did coffee drinking begin in Arabia?", hints: ["Sufis"] },
		relevant: [{ source: "en-coffee-01.md", text: "The earliest reports of coffee drinking pertain to the plant's use among the Sufis of Yemen in southern Arabia in the middle of the 15th century." }] },
	{ id: "coffee-java-americas", slice: "en", set: "calibration",
		query: { text: "Where was coffee grown after Yemen, and when did it reach the Americas?" },
		relevant: [{ source: "en-coffee-01.md", text: "As it gained in popularity, coffee started to be cultivated in Java in the 17th century and the Americas from the 18th century." }] },
	{ id: "sun-core-fusion", slice: "en", set: "calibration",
		query: { text: "What does the Sun fuse in its core, and what does it turn into?" },
		relevant: [
			{ source: "en-sun-01.md", grade: 3, text: "Through most of the Sun's life, energy has been produced by nuclear fusion in the core region through the proton–proton chain; this process converts hydrogen into helium." },
			{ source: "en-sun-01.md", grade: 2, text: "In the current photosphere, the helium fraction is reduced, and the metallicity is only 84% of what it was in the protostellar phase (before nuclear fusion in the core started)." },
		] },
	{ id: "pilsner-barrels-year", slice: "en", set: "calibration",
		query: { text: "How many barrels of beer does Pilsner Urquell brew every year?" },
		relevant: [] },
	{ id: "judith-bridge-flood", slice: "en", set: "held-out",
		query: { text: "What happened to the Judith Bridge and when?" },
		relevant: [{ source: "en-bridge-01.md", text: "The bridge replaced the old Judith Bridge built 1158–1172 that had been severely damaged by a flood in 1342." }] },
	{ id: "forest-terrain", slice: "en", set: "held-out",
		query: { text: "What does the terrain of the Bohemian Forest look like?" },
		relevant: [
			{ source: "en-forest-02.md", grade: 3, text: "The Bohemian Forest consists of densely forested mountains with an average elevation of 800–1,400 metres (2,600–4,600 ft)." },
			{ source: "en-forest-02.md", grade: 2, text: "Typical for the Bohemian Forest are plateaus of about 1,000–1,200 metres (3,300–3,900 ft) elevation with fairly harsh climatic conditions and numerous peat bogs." },
		] },
	{ id: "coffee-caffeine-content", slice: "en", set: "held-out",
		query: { text: "How much caffeine does a typical brewed coffee contain?" },
		relevant: [{ source: "en-coffee-02.md", text: "Brewed coffee made from typical grounds and tap water is 99.4% water and contains 40 mg of caffeine per 100 ml with no essential nutrients in significant content." }] },
	{ id: "castle-garden-tickets", slice: "en", set: "held-out",
		query: { text: "How much does a ticket to the Prague Castle gardens cost?" },
		relevant: [] },

	// --- cs: Czech query, Czech corpus ---
	{ id: "vltava-length-mouth", slice: "cs", set: "calibration",
		query: { text: "Jak dlouhá je Vltava a kam se vlévá?" },
		relevant: [
			{ source: "cs-vltva-01.md", grade: 3, text: "Vltava (německy Moldau) je s délkou 430,2 km nejdelší řekou na území Česka." },
			{ source: "cs-vltva-01.md", grade: 3, text: "Protéká mimo jiné Českým Krumlovem, Českými Budějovicemi a Prahou a ústí zleva do Labe v Mělníku." },
			{ source: "cs-vltva-01.md", grade: 1, text: "Před několika milióny let odtékala horní část Vltavy do Dunaje." },
		] },
	{ id: "beer-composition-water", slice: "cs", set: "calibration",
		query: { text: "Z čeho se skládá pivo a kolik z toho je voda?" },
		relevant: [
			{ source: "cs-pivo-01.md", grade: 3, text: "Základními složkami piva jsou voda, zdroj škrobu, jako je sladový ječmen nebo sladová kukuřice (např. při výrobě piva Tiswin a Tesgüino), který se může zcukřit (přeměnit na cukry) a následně zkvasit (přeměnit na etanol a oxid uhličitý), pivovarské kvasinky (v provozní praxi nazývají „kvasnice“), které způsobují kvašení, a aromatické látky, jako je chmel." },
			{ source: "cs-pivo-01.md", grade: 2, text: "Voda je hlavní složkou piva, tvoří 93 % jeho hmotnosti." },
		] },
	{ id: "stout-water-dublin", slice: "cs", set: "calibration",
		query: { text: "Jaká voda vyhovuje vaření stoutu?" },
		relevant: [{ source: "cs-pivo-01.md", text: "Podle regionální geologie je tvrdá voda v Dublinu vhodná pro výrobu piva typu stout, jako je Guinness, zatímco měkká voda v Plzeňském kraji je ideální pro vaření piva plzeňského typu (světlý ležák), jako je Prazdroj." }] },
	{ id: "sumava-borders", slice: "cs", set: "calibration",
		query: { text: "Které pohoří leží na hranicích Česka, Rakouska a Bavorska?" },
		relevant: [{ source: "cs-sumava-01.md", text: "Šumava (německy Böhmerwald [ˈbøːmɐˌvalt]IPA) je rozsáhlé pohoří na hranicích Česka, Rakouska a německého Bavorska." }] },
	{ id: "carp-black-style", slice: "cs", set: "calibration",
		query: { text: "Jak se připravoval kapr dříve, než se začal obalovat ve strouhance?", exclude: ["bramborový salát"] },
		relevant: [{ source: "cs-vanoce-01.md", text: "Do té doby byl mnohem populárnější tzv. kapr načerno podávaný s knedlíky, který byl připravován s hutnou omáčkou s přídavkem švestkových povidel, perníku, vlašských ořechů nebo mandlí a piva." }] },
	{ id: "bridge-visitors-year", slice: "cs", set: "calibration",
		query: { text: "Kolik lidí ročně projde po Karlově mostě?" },
		relevant: [] },
	{ id: "bridge-nepomuk-museum", slice: "cs", set: "held-out",
		query: { text: "Jaké muzeum připomíná sochařskou výzdobu mostu a Jana Nepomuckého?" },
		relevant: [{ source: "cs-most-02.md", text: "Tématem další části výstavy je sochařská výzdoba mostu a v té souvislosti zejména Jan Nepomucký, jehož umučené tělo bylo svrženo do Vltavy právě z Karlova mostu." }] },
	{ id: "prague-metropolitan-area", slice: "cs", set: "held-out",
		query: { text: "Kolik lidí žije v Praze včetně aglomerace?" },
		relevant: [{ source: "cs-praha-01.md", text: "Praha se rozkládá na území 496 km² a žije zde okolo 1,4 milionu obyvatel, v pražské metropolitní oblasti žije zhruba 2,1 milionu obyvatel." }] },
	{ id: "sun-core-helium", slice: "cs", set: "held-out",
		query: { text: "Proč je v jádře Slunce více helia než na povrchu?" },
		relevant: [{ source: "cs-slunce-02.md", text: "V jádře vlivem jaderných reakcí je větší obsah helia než na jeho povrchu. Předpokládá se, že v jádře je vodík zastoupen již 34 % a helium 64 %." }] },
	{ id: "vltava-current-speed", slice: "cs", set: "held-out",
		query: { text: "Jaká je průměrná rychlost proudu Vltavy?" },
		relevant: [] },

	// --- normalization: typos, missing diacritics, inflections ---
	{ id: "vltava-length-typo", slice: "normalization", set: "calibration",
		query: { text: "Jak dlouha je Vltava?" },
		relevant: [{ source: "cs-vltva-01.md", text: "Vltava (německy Moldau) je s délkou 430,2 km nejdelší řekou na území Česka." }] },
	{ id: "rur-play-author", slice: "normalization", set: "calibration",
		query: { text: "Kdo napsal hru RUR?", hints: ["robot"] },
		relevant: [{ source: "cs-capek-02.md", text: "Ve svých dílech mnohdy vyjadřoval obavu, že jednou technika získá moc nad člověkem (R.U.R., Krakatit, Továrna na absolutno)." }] },
	{ id: "bridge-stone-laying", slice: "normalization", set: "calibration",
		query: { text: "kdy byl polozen zakladni kamen Karlova mostu" },
		relevant: [{ source: "cs-most-01.md", text: "Kronikář Beneš Krabice z Veitmile jako poslední informaci k roku 1357 píše, že „císař položil základní neboli první kámen v základu nového mostu na břehu blízko kláštera svatého Klimenta“." }] },
	{ id: "beer-extra-substances", slice: "normalization", set: "calibration",
		query: { text: "Co obsahuje pivo krome alkoholu a vody?" },
		relevant: [{ source: "cs-pivo-01.md", text: "Kromě alkoholu obsahuje pivo také přibližně 2 000 dalších látek." }] },
	{ id: "capek-death", slice: "normalization", set: "calibration",
		query: { text: "Kde a kdy umřel Karel Čapek?" },
		relevant: [{ source: "cs-capek-01.md", text: "Karel Čapek, rodným jménem Karel Antonín Čapek (9. ledna 1890 Malé Svatoňovice – 25. prosince 1938 Praha) byl český spisovatel, intelektuál, novinář, dramatik, překladatel a amatérský fotograf." }] },
	{ id: "sumava-snow-january", slice: "normalization", set: "calibration",
		query: { text: "kolik snehu napadne na sumave v lednu" },
		relevant: [] },
	{ id: "sumava-highest-peak-nodiacritics", slice: "normalization", set: "held-out",
		query: { text: "jaka je nejvyssi hora sumavy na ceske strane" },
		relevant: [{ source: "cs-sumava-02.md", text: "Nejvyšší horou Šumavy je Velký Javor (Großer Arber) v Německu (1456 metrů), na české straně hranice je to Plechý (1378 metrů) ležící v geomorfologickém okrsku Plešská hornatina." }] },
	{ id: "plzen-first-brew", slice: "normalization", set: "held-out",
		query: { text: "kdy byla uvarena prvni varka plzenskeho piva" },
		relevant: [{ source: "cs-plzen-01.md", text: "Roku 1839 bylo rozhodnuto o založení Měšťanského pivovaru (Bürgerliches Brauhaus, později Prazdroj) a 5. října 1842 v něm bavorský sládek Josef Groll uvařil první várku piva." }] },
	{ id: "czech-beer-alcohol", slice: "normalization", set: "held-out",
		query: { text: "Jaky obsah alkoholu maji ceska piva nejcasteji?" },
		relevant: [{ source: "cs-pivo-01.md", text: "Pivo může obsahovat od 0,5 do cca 20 procent alkoholu, v českých pivech je alkoholu nejčastěji mezi 4–6 %." }] },
	{ id: "vltava-through-prague-typo", slice: "normalization", set: "held-out",
		query: { text: "Ktera reka protyka Prahou a kam se vléva?" },
		relevant: [{ source: "cs-vltva-01.md", text: "Protéká mimo jiné Českým Krumlovem, Českými Budějovicemi a Prahou a ústí zleva do Labe v Mělníku." }] },
];

const SLICES = new Set(["en-to-cs", "cs-to-en", "mixed-language", "en", "cs", "normalization"]);
const SETS = new Set(["calibration", "held-out"]);
const GRADES = new Set([1, 2, 3]);

// ---------------------------------------------------------------------------
// Minimal HTML-to-Markdown extraction. Only h1-h4 headings and paragraphs are
// kept; everything else (tables, figures, references, styles, scripts) is
// dropped with its content.
// ---------------------------------------------------------------------------
const SKIP_TAGS = new Set([
	"style", "script", "head", "table", "figure", "figcaption", "nav", "aside",
	"noscript", "template", "form", "select", "option", "button", "svg", "math",
	"iframe", "object", "audio", "video", "sup", "header", "footer", "map",
]);
const VOID_TAGS = new Set(["link", "meta", "base", "img", "br", "hr", "input", "area", "source", "track", "wbr", "col"]);

const NAMED_ENTITIES = {
	amp: "&", lt: "<", gt: ">", quot: '"', apos: "'",
	nbsp: " ", mdash: "—", ndash: "–", hellip: "…",
	ldquo: "“", rdquo: "”", lsquo: "‘", rsquo: "’", sbquo: "‚", bdquo: "„",
	laquo: "«", raquo: "»", times: "×", divide: "÷", plusmn: "±", deg: "°",
	micro: "µ", middot: "·", bull: "•", euro: "€", copy: "©", reg: "®",
	trade: "™", sect: "§", para: "¶", dagger: "†", prime: "′", Prime: "″",
	frac12: "½", frac14: "¼", frac34: "¾", sup1: "¹", sup2: "²", sup3: "³",
};
const ACCENTED = {
	aacute: "á", ccaron: "č", dcaron: "ď", eacute: "é", ecaron: "ě", iacute: "í",
	ncaron: "ň", oacute: "ó", rcaron: "ř", scaron: "š", tcaron: "ť", uacute: "ú",
	uring: "ů", yacute: "ý", zcaron: "ž", agrave: "à", egrave: "è", igrave: "ì",
	ograve: "ò", ugrave: "ù", acirc: "â", ecirc: "ê", icirc: "î", ocirc: "ô",
	ucirc: "û", auml: "ä", euml: "ë", iuml: "ï", ouml: "ö", uuml: "ü", yuml: "ÿ",
	aelig: "æ", oslash: "ø", aring: "å", otilde: "õ", ntilde: "ñ", ccedil: "ç",
	szlig: "ß", eth: "ð", thorn: "þ", atilde: "ã", ordf: "ª", ordm: "º",
};
for (const [key, value] of Object.entries(ACCENTED)) {
	NAMED_ENTITIES[key] = value;
	NAMED_ENTITIES[key[0].toUpperCase() + key.slice(1)] = value.toUpperCase();
}

function decodeEntities(text, unknown) {
	return text.replace(/&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]*);/g, (whole, body) => {
		if (body[0] === "#") {
			const code = body[1] === "x" || body[1] === "X"
				? Number.parseInt(body.slice(2), 16)
				: Number.parseInt(body.slice(1), 10);
			return Number.isFinite(code) && code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : "";
		}
		const named = NAMED_ENTITIES[body];
		if (named === undefined) {
			unknown?.add(whole);
			return "";
		}
		return named;
	});
}

function normalizeText(text) {
	return text.replace(/[\t\n\r \u00a0]+/g, " ").trim();
}

function findTagEnd(html, start) {
	let quote = null;
	for (let i = start + 1; i < html.length; i++) {
		const ch = html[i];
		if (quote) {
			if (ch === quote) quote = null;
		} else if (ch === '"' || ch === "'") {
			quote = ch;
		} else if (ch === ">") {
			return i;
		}
	}
	return -1;
}

// Returns flat blocks: { kind: "heading"|"para", level, section, text }.
// `section` counts h2 headings; the lead part before the first h2 is 0.
export function extractBlocks(html) {
	const blocks = [];
	const unknown = new Set();
	let section = 0;
	let target = null;
	const skipStack = [];

	const flush = () => {
		if (!target) return;
		if (target.kind === "heading" && target.level === 2) section++;
		const text = normalizeText(decodeEntities(target.buf, unknown));
		if (text) blocks.push({ kind: target.kind, level: target.level, section, text });
		target = null;
	};

	let pos = 0;
	while (pos < html.length) {
		if (html.startsWith("<!--", pos)) {
			const end = html.indexOf("-->", pos + 4);
			pos = end === -1 ? html.length : end + 3;
			continue;
		}
		if (html[pos] !== "<") {
			const lt = html.indexOf("<", pos);
			const end = lt === -1 ? html.length : lt;
			if (target && skipStack.length === 0) target.buf += html.slice(pos, end);
			pos = end;
			continue;
		}
		const tagEnd = findTagEnd(html, pos);
		if (tagEnd === -1) throw new Error("unterminated tag in HTML");
		const raw = html.slice(pos, tagEnd + 1);
		pos = tagEnd + 1;

		const isClose = raw.startsWith("</");
		const selfClosing = raw.endsWith("/>");
		const name = (raw.match(/^<\/?([a-zA-Z][a-zA-Z0-9]*)/) ?? [])[1]?.toLowerCase() ?? null;
		if (!name) continue;

		if (skipStack.length > 0) {
			const top = skipStack[skipStack.length - 1];
			if (isClose && name === top) skipStack.pop();
			else if (!isClose && !selfClosing && name === top) skipStack.push(name);
			continue;
		}
		if (!isClose && VOID_TAGS.has(name)) continue;
		if (!isClose && /typeof="mw:Extension\/references"|class="[^"]*references/.test(raw)) {
			skipStack.push(name);
			continue;
		}
		if (!isClose && SKIP_TAGS.has(name)) {
			if (!selfClosing) skipStack.push(name);
			continue;
		}
		if (isClose) {
			if (name >= "h1" && name <= "h4" && target?.kind === "heading") flush();
			else if (name === "p" && target?.kind === "para") flush();
			continue;
		}
		if (name >= "h1" && name <= "h4") {
			flush();
			target = { kind: "heading", level: Number(name[1]), buf: "" };
			continue;
		}
		if (name === "p") {
			if (target?.kind !== "para") {
				flush();
				target = { kind: "para", level: 0, buf: "" };
			}
			continue;
		}
		if (name === "br" && target) target.buf += " ";
	}
	flush();
	if (unknown.size > 0) console.error(`warning: unhandled entities: ${[...unknown].join(" ")}`);
	return blocks;
}

export function renderCorpusFile(article, blocks) {
	let chosen = article.sections
		? blocks.filter((b) => b.section >= article.sections[0] && b.section <= article.sections[1])
		: blocks;
	if (article.paras) {
		const [from, to] = article.paras;
		let seen = -1;
		const filtered = chosen.filter((b) => b.kind !== "para" || (++seen >= from && seen <= to));
		if (filtered.length) chosen = filtered;
	}
	if (!chosen.length) throw new Error(`no blocks selected for ${article.file}`);
	// Drop headings whose section carries no paragraph in the excerpt (their
	// content was lists or tables that extraction does not keep).
	const pruned = [];
	for (let i = 0; i < chosen.length; i++) {
		const block = chosen[i];
		if (block.kind === "heading") {
			let hasContent = false;
			for (let j = i + 1; j < chosen.length; j++) {
				const next = chosen[j];
				if (next.kind === "heading" && next.level <= block.level) break;
				if (next.kind === "para") {
					hasContent = true;
					break;
				}
			}
			if (!hasContent) continue;
		}
		pruned.push(block);
	}
	const headings = pruned.filter((b) => b.kind === "heading");
	const top = headings.length ? Math.min(...headings.map((b) => b.level)) : null;
	const parts = [];
	if (top === null && article.sections) parts.push(`# ${article.title}`);
	for (const block of pruned) {
		if (block.kind === "heading") parts.push("#".repeat(block.level - top + 1) + " " + block.text);
		else parts.push(block.text);
	}
	return parts.join("\n\n") + "\n";
}

function articleUrl(article) {
	const title = encodeURIComponent(article.title.replace(/ /g, "_"));
	return `https://${article.lang}.wikipedia.org/api/rest_v1/page/html/${title}/${article.revid}`;
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function fetchArticleHtml(article) {
	const url = articleUrl(article);
	for (let attempt = 1; attempt <= 5; attempt++) {
		const res = await fetch(url, { headers: { "user-agent": USER_AGENT } });
		if (res.ok) return await res.text();
		if (res.status === 429 || res.status >= 500) {
			const wait = attempt * 5000;
			console.error(`  HTTP ${res.status} for ${article.lang}:${article.title}, retrying in ${wait} ms`);
			await sleep(wait);
			continue;
		}
		throw new Error(`fetch failed for ${article.lang}:${article.title} rev ${article.revid}: HTTP ${res.status}`);
	}
	throw new Error(`fetch failed after retries for ${article.lang}:${article.title} rev ${article.revid}`);
}

function countSpan(text, span) {
	let count = 0;
	let at = text.indexOf(span);
	while (at !== -1) {
		count++;
		at = text.indexOf(span, at + 1);
	}
	return count;
}

// ---------------------------------------------------------------------------
// Generation and validation
// ---------------------------------------------------------------------------
async function generate(outDir) {
	const corpusDir = path.join(outDir, "corpus");
	await mkdir(corpusDir, { recursive: true });
	const fetched = new Date().toISOString().slice(0, 10);
	const provenance = [];

	for (const article of ARTICLES) {
		const html = await fetchArticleHtml(article);
		const markdown = renderCorpusFile(article, extractBlocks(html));
		await writeFile(path.join(corpusDir, article.file), markdown, "utf8");
		provenance.push({
			source_id: article.file,
			title: article.title,
			language: article.lang,
			url: articleUrl(article),
			revision: String(article.revid),
			license: LICENSE,
			fetched,
		});
		console.log(`${article.file} ${Buffer.byteLength(markdown, "utf8")} bytes`);
		await sleep(1500);
	}

	provenance.sort((a, b) => (a.source_id < b.source_id ? -1 : 1));
	const manifest = { name: DATASET_NAME, provenance };
	await writeFile(path.join(outDir, "manifest.json"), JSON.stringify(manifest, null, "\t") + "\n", "utf8");
	await writeFile(path.join(outDir, "cases.json"), JSON.stringify(CASES, null, "\t") + "\n", "utf8");
}

async function validateDataset(outDir) {
	const problems = [];
	const corpusDir = path.join(outDir, "corpus");
	const corpus = new Map();
	for (const entry of await readdir(corpusDir)) {
		if (!entry.endsWith(".md")) continue;
		corpus.set(entry, await readFile(path.join(corpusDir, entry), "utf8"));
	}

	const manifest = JSON.parse(await readFile(path.join(outDir, "manifest.json"), "utf8"));
	const covered = new Set(manifest.provenance.map((p) => p.source_id));
	for (const file of corpus.keys()) {
		if (!covered.has(file)) problems.push(`manifest provenance missing corpus file ${file}`);
	}
	for (const p of manifest.provenance) {
		if (!corpus.has(p.source_id)) problems.push(`manifest provenance covers absent file ${p.source_id}`);
		if (!p.title || !p.language || !p.url || !p.revision || p.license !== LICENSE) {
			problems.push(`incomplete provenance entry for ${p.source_id}`);
		}
	}

	const cases = JSON.parse(await readFile(path.join(outDir, "cases.json"), "utf8"));
	const ids = new Set();
	for (const c of cases) {
		if (ids.has(c.id)) problems.push(`duplicate case id ${c.id}`);
		ids.add(c.id);
		if (!SLICES.has(c.slice)) problems.push(`${c.id}: unknown slice ${c.slice}`);
		if (!SETS.has(c.set)) problems.push(`${c.id}: unknown set ${c.set}`);
		if (!c.query?.text) problems.push(`${c.id}: missing query text`);
		for (const key of ["hints", "require", "exclude"]) {
			if (c.query?.[key] !== undefined && !(Array.isArray(c.query[key]) && c.query[key].length)) {
				problems.push(`${c.id}: query.${key} must be a non-empty array when present`);
			}
		}
		for (const span of c.relevant ?? []) {
			const source = corpus.get(span.source);
			if (source === undefined) {
				problems.push(`${c.id}: relevant span names absent file ${span.source}`);
				continue;
			}
			const count = countSpan(source, span.text);
			if (count === 0) problems.push(`${c.id}: span not found in ${span.source}`);
			else if (count > 1) problems.push(`${c.id}: span occurs ${count}x in ${span.source}`);
			if (span.grade !== undefined && !GRADES.has(span.grade)) problems.push(`${c.id}: bad grade ${span.grade}`);
		}
	}

	const perSliceSet = {};
	const perLanguageSet = {};
	for (const c of cases) {
		perSliceSet[c.slice] ??= { calibration: 0, "held-out": 0, unanswerable: 0 };
		perSliceSet[c.slice][c.set]++;
		if ((c.relevant ?? []).length === 0) perSliceSet[c.slice].unanswerable++;
		const langs = new Set((c.relevant ?? []).map((s) => s.source.split("-")[0]));
		const lang = langs.size === 1 ? [...langs][0] : "mixed";
		perLanguageSet[lang] ??= { calibration: 0, "held-out": 0 };
		perLanguageSet[lang][c.set]++;
	}

	console.log(`\ncorpus: ${corpus.size} files, ${[...corpus.values()].reduce((n, t) => n + Buffer.byteLength(t, "utf8"), 0)} bytes`);
	console.log("\ncases per slice and set:");
	for (const slice of Object.keys(perSliceSet).sort()) {
		const row = perSliceSet[slice];
		console.log(`  ${slice.padEnd(16)} calibration ${String(row.calibration).padStart(2)}  held-out ${String(row["held-out"]).padStart(2)}  unanswerable ${row.unanswerable}`);
	}
	console.log("\ncases per target language and set:");
	for (const lang of Object.keys(perLanguageSet).sort()) {
		const row = perLanguageSet[lang];
		console.log(`  ${lang.padEnd(16)} calibration ${String(row.calibration).padStart(2)}  held-out ${String(row["held-out"]).padStart(2)}`);
	}

	for (const slice of SLICES) {
		const row = perSliceSet[slice];
		if (!row || row.calibration === 0 || row["held-out"] === 0) {
			problems.push(`slice ${slice} must appear in both calibration and held-out`);
		}
	}
	if (problems.length > 0) {
		console.error(`\nvalidation failed with ${problems.length} problem(s):`);
		for (const problem of problems) console.error(`  - ${problem}`);
		process.exit(1);
	}
	console.log("\nvalidation passed");
}

async function main() {
	const args = process.argv.slice(2);
	const validateOnly = args.includes("--validate");
	const outIndex = args.indexOf("--out");
	if (outIndex !== -1 && !args[outIndex + 1]) throw new Error("--out requires a directory");
	const outDir = outIndex === -1
		? path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "datasets", DATASET_NAME)
		: path.resolve(args[outIndex + 1]);
	const rest = args.filter((a, i) => a !== "--validate" && i !== outIndex && i !== outIndex + 1);
	if (rest.length > 0) throw new Error(`unknown arguments: ${rest.join(" ")}`);

	if (validateOnly) {
		await validateDataset(outDir);
	} else {
		await generate(outDir);
		await validateDataset(outDir);
	}
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	await main();
}
