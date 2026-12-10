# riddle-vault

Desktop-App für **Windows und Linux**, die einen USB-Stick in einen verschlüsselten Tresor verwandelt.
Entsperrt wird nicht mit einem Passwort, sondern mit einem **Rätsel**:

- **Bildauswahl:** aus vom Besitzer hinterlegten Bildern müssen die richtigen (optional in richtiger Reihenfolge) angeklickt werden.
- **Fragen mit Sprachverständnis:** Antworten werden nicht zeichengenau verglichen, sondern normalisiert
  (Groß/Klein, Umlaute, Wortformen, Füllwörter, Synonyme), sodass sinngleiche Formulierungen akzeptiert werden.
- **k-von-n:** optional reicht es, z. B. 3 von 5 Fragen richtig zu beantworten (Shamir Secret Sharing).

Beim Einstecken zeigt der Stick einen **Startbildschirm** mit Video und Text (über einen Launcher auf dem Stick,
da Windows kein Autorun mehr erlaubt).

## Status
Planungsphase. Architektur und offene Fragen siehe Projekt-Thread.

## Geplante Eckpunkte (vorläufig)
- Krypto: Argon2id (speicherhart) zur Schlüsselableitung, XChaCha20-Poly1305 für die Daten, Shamir für k-von-n.
- Stick-Layout: kleine unverschlüsselte Partition (Launcher für Win+Linux, Video, Text) + verschlüsselter Container.
- Alles offline, keine Cloud, keine Telemetrie.

## Sicherheitsgrenzen
Wissensfragen und Bildauswahl haben wenig Entropie. Wer den Stick kopiert, kann offline beliebig oft raten;
Fehlversuchssperren oder Selbstzerstörung sind daher wirkungslos. Für hohe Sicherheit ist ein optionaler
Zusatzfaktor (Passphrase oder Hardware-Token) vorgesehen.
