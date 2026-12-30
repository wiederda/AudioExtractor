# AudioExtractor

AudioExtractor speichert Audiospuren aus Videodateien als einzelne Audiodateien. Du kannst mehrere Videos hinzufügen, pro Video die gewünschten Spuren auswählen und die Verarbeitung für alle Dateien gemeinsam starten.

Beim **Extrahieren** bleibt die Audiospur unverändert. Beim **Konvertieren** wählst du ein Zielformat wie MP3, FLAC oder WAV. Die Originalvideos bleiben erhalten.

## Schnellstart

1. Starte AudioExtractor. Falls FFmpeg fehlt, öffne links **FFmpeg** und installiere es über die FFmpeg-Verwaltung.
2. Öffne **Dateien** und wähle **Dateien hinzufügen** oder **Ordner hinzufügen**. Du kannst Videos auch per Drag & Drop in das Fenster ziehen.
3. Warte, bis die Analyse abgeschlossen ist. Öffne **Audiospuren**, wähle eine Datei und markiere die gewünschten Spuren.
4. Öffne **Ausgabe**. Wähle **Extrahieren (Stream Copy)** oder **Konvertieren** und bei Bedarf das Zielformat. Prüfe den Ausgabeort und das Namensschema.
5. Starte die Verarbeitung über **Verarbeitung** → **Extraktion starten** oder über die Schaltfläche in der Verarbeitungsansicht.
6. In **Verarbeitung** siehst du den Fortschritt und die Ergebnisse. Jede ausgewählte Spur erzeugt eine eigene Audiodatei.

## Dateien und Audiospuren auswählen

- Unterstützt werden unter anderem MP4, MKV, AVI und MOV. Nach dem Hinzufügen werden die Dateien automatisch analysiert, sobald FFmpeg verfügbar ist.
- Wähle eine Datei in der Liste aus, um ihre Details zu sehen. Bei fehlenden Dateien oder Analysefehlern zeigt die Anwendung einen Hinweis an.
- In **Audiospuren** kannst du Sprache, Codec, Kanäle und weitere Angaben prüfen. Mit dem Sprachfilter schränkst du die angezeigten Spuren ein.
- Mit **Alle auswählen** und **Keine auswählen** änderst du die Spurauswahl der gewählten Datei. Über **Auswahl auf andere Dateien übertragen** kannst du die Auswahl auf weitere analysierte Dateien anwenden. Prüfe danach bei Bedarf die einzelnen Dateien.

## Ausgabe einstellen

**Extrahieren (Stream Copy)** kopiert die Originalspur ohne Neukodierung. Das Ausgabeformat richtet sich nach dem Codec der Spur, beispielsweise AAC, AC3 oder DTS. Nicht unterstützte Codecs werden mit einer Meldung übersprungen.

**Konvertieren** bietet MP3, FLAC, WAV, AAC, OPUS und M4A. Je nach Format stehen Einstellungen für Bitrate, Kanäle und Abtastrate zur Verfügung. MP3 verwendet standardmäßig 192 kbit/s CBR. Für MP3 lassen sich auch VBR und weitere Optionen einstellen.

Unter **Ausgabeort und Dateinamen** kannst du die Audiodateien im jeweiligen Quellordner oder in einem gemeinsamen Zielordner ablegen. Das Namensschema unterstützt folgende Platzhalter

| Platzhalter | Bedeutung |
| --- | --- |
| `{name}` | Name des Videos ohne Dateiendung |
| `{lang}` | Sprachcode |
| `{track}` | Spurnummer, beginnend bei 1 |
| `{index}` | Stream-Index |
| `{codec}` | Audiocodec |
| `{title}` | Spurtitel, sofern vorhanden |

Beispiel `{name}_{lang}` ergibt etwa `Film_DE.mp3`. Bei vorhandenen Ausgabedateien ergänzt die Anwendung standardmäßig ein Suffix wie `_2`. Das Überschreiben kannst du in den Einstellungen ausdrücklich aktivieren.

## Verarbeitung verwalten

In **Verarbeitung** kannst du den Fortschritt einzelner Aufträge verfolgen, pausieren, fortsetzen oder Aufträge abbrechen. Beim Pausieren werden keine neuen Aufträge gestartet. Bereits laufende Aufträge werden zu Ende geführt.

Du kannst nach einem abgeschlossenen Lauf weitere Videos hinzufügen. Erfolgreich verarbeitete Spuren bleiben in der Übersicht und werden beim nächsten Start übersprungen. Fehlgeschlagene oder abgebrochene Spuren können erneut verarbeitet werden. Zum bewussten erneuten Verarbeiten einer erfolgreichen Spur entferne die betreffende Datei aus der Liste und füge sie erneut hinzu.

Wenn du das Fenster während einer Verarbeitung schließt, kannst du weiterarbeiten oder den Abbruch bestätigen. Nach der Bestätigung wird das Fenster ausgeblendet. Der Prozess beendet sich, sobald die laufenden Aufträge aufgeräumt sind.

## FFmpeg und Einstellungen

FFmpeg und ffprobe werden für Analyse und Verarbeitung benötigt. Die Anwendung sucht nach einer vorhandenen Installation. Unter **FFmpeg** kannst du den Status prüfen und eine verwaltete Installation oder ein Update starten. Dafür ist eine Internetverbindung erforderlich. Die heruntergeladene Installation wird geprüft, bevor sie verwendet wird.

Über **Einstellungen** kannst du unter anderem die Anzahl gleichzeitiger Aufträge, das Farbschema, Ausgabeformate und das Verhalten bei der FFmpeg-Updateprüfung beim Beenden ändern. Änderungen werden automatisch gespeichert.

## Sitzungen

Die Dateiliste, Spurauswahl und der Stand erfolgreich verarbeiteter Spuren werden automatisch in der Sitzung gespeichert und beim nächsten Start wiederhergestellt. Über **Datei** kannst du eine Sitzung auch gezielt speichern oder laden. Verschobene oder gelöschte Quelldateien werden als fehlend angezeigt. Laufende Aufträge werden nach einem Neustart nicht automatisch fortgesetzt.

Einstellungen und Sitzungen liegen im Konfigurationsverzeichnis des Benutzerkontos. Die verwaltete FFmpeg-Installation und Protokolle liegen im Benutzer-Datenverzeichnis. Für die Medienverarbeitung werden keine Videos an einen Cloud-Dienst übertragen.

## Für Entwickler

Zum Bauen werden Rust ab 1.88 und das benachbarte Repository `rust-core` benötigt. Die gemeinsamen Crates werden über `../rust-core/crates/*` eingebunden.

```powershell
cargo run --release
cargo build --release
cargo test
```

Die Anwendung unterstützt Windows x64, Linux x64 sowie macOS auf ARM64 und x64. Ende-zu-Ende-Tests benötigen FFmpeg und ffprobe. Netzwerkabhängige Downloadtests sind standardmäßig deaktiviert und lassen sich mit `cargo test --test ffmpeg_download -- --ignored --nocapture` starten.

| Bereich | Verzeichnis |
| --- | --- |
| Oberfläche | `src/ui/` |
| Anwendungszustand | `src/app/` |
| Medienanalyse und Ausgabe | `src/media/` |
| FFmpeg-Verwaltung | `src/ffmpeg/` |
| Warteschlange und Fortschritt | `src/processing/` |
| Einstellungen und Sitzung | `src/config/` |
