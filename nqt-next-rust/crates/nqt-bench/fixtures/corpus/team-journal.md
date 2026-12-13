# Provozní deník

## 5. února — Hosting

Přešli jsme na Hetzner, protože AWS byl pro náš málo vytížený web příliš drahý. Nové kontejnery běží ve Falkensteinu a databáze zůstala u původního poskytovatele do konce kvartálu.

Před změnou jsme každý týden ručně kontrolovali faktury. Fakturace za přenos mezi zónami přitom přicházela s několikadenním zpožděním. Na schůzce jsme prošli tabulku rozpočtu, domluvili si pravidelný termín kontroly a nechali vypnuté nepoužívané prostředí pro školení. Zákaznické účty jsme při přesunu neměnili.

## 12. února — Zálohy

Databázové zálohy šifrujeme klíčem z trezoru a posíláme je do odděleného bucketu v Helsinkách. Obnovu zkoušíme každé první pondělí v měsíci.

Aby šla zkouška jednoznačně vyhodnotit, používáme prázdnou databázi, několik kontrolních účtů a seznam očekávaných tabulek. Záznam o době obnovení ukládáme do sdíleného kalendáře. Před prvním pokusem nám chyběla oprávnění k vytvoření dočasné sítě. Přidali jsme proto samostatný účet pro cvičení, který nemá přístup k produkčnímu clusteru. Čištění testovacího prostředí se spouští až po uložení výsledků.

## 19. února — Oznámení o výpadku

Status page jsme přesunuli mimo produkční síť, aby byla dostupná i při výpadku naší hlavní služby.

Pro oznámení zákazníkům používáme šablonu se třemi poli: co je ovlivněno, kdy stav znovu ověříme a kam poslat další informace. Jeden člověk má na starost komunikaci a druhý kontroluje měření. Před uzavřením události vždy zkusíme otevřít web z jiné sítě. U veřejného přehledu držíme stejné názvy služeb jako na podpoře, aby lidé nemuseli hádat, která část aplikace se jich týká.

## 26. února — Vypršení certifikátu

Monitor AX9-CERT-WATCH upozorňuje čtrnáct dní před vypršením TLS certifikátu.

Nejdřív jsme upozornění zkoušeli jen na uzavřené testovací doméně. Několik starších klientů ještě používalo vlastní seznam důvěryhodných autorit. Podpora jim proto poslala termín změny s předstihem. Do přehledu jsme přidali sloupec, kde je vidět, kdo odpovídá za každý certifikát. Původní upomínku z kalendáře jsme po dvou týdnech zrušili.

## 5. března — Sklad

Náhradní síťové kabely jsou v modré skříni vedle tiskárny štítků.

Do skříně jsme přidali přihrádky podle délky. Přebytečné napájecí adaptéry zatím zůstanou v krabici u vchodu. Inventuru uděláme po příštím setkání dobrovolníků; do té doby stačí zapsat chybějící součástky do žlutého sešitu. Směna má nově na konci dne pět minut na úklid pracovního stolu. Zamčený šuplík se záručními doklady se do běžné inventury nepočítá.
