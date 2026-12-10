import { fileUrl, inDemo, type Card, type Shoot } from "../api";
import { formatBytes, formatSpan } from "../lib/format";
import { t } from "../strings";

interface LibraryProps {
  shoots: Shoot[];
  cards: Card[];
  importing: boolean;
  /** A card import is running; another cannot start. */
  copying: boolean;
  onImport: () => void;
  onImportCard: (card: Card) => void;
  onChooseCard: () => void;
  onOpen: (shootId: string) => void;
}

export function Library({ shoots, cards, importing, copying, onImport, onImportCard, onChooseCard, onOpen }: LibraryProps) {
  const total = shoots.reduce((sum, shoot) => sum + shoot.photoCount, 0);

  return (
    <div className="library">
      <header className="library-head">
        <div className="wordmark">
          Frame<em>Scout</em>
          {inDemo && <span className="demo-badge">{t.demoBadge}</span>}
        </div>
        <div className="library-actions">
          <button className="ghost-button" onClick={onChooseCard} disabled={copying || inDemo}>
            {t.importCard}
          </button>
          <button className="pencil-button" onClick={onImport} disabled={importing || inDemo}>
            <span aria-hidden className="plus">{t.plus}</span>
            {importing ? t.importing : t.importFolder}
          </button>
        </div>
      </header>

      {cards.length > 0 && (
        <section className="card-strip" aria-label={t.card.plugged}>
          <span className="faint">{t.card.plugged}</span>
          {cards.map((card) => (
            <button key={card.root} className="card-chip" onClick={() => onImportCard(card)} disabled={copying}>
              <strong>{card.label}</strong>
              <span className="mono faint">{t.card.summary(card.photos, formatBytes(card.bytes))}</span>
              <span className="card-chip-go">{t.card.importThis}</span>
            </button>
          ))}
        </section>
      )}

      {shoots.length === 0 ? (
        <section className="library-empty">
          <h1>{t.noShootsTitle}</h1>
          <p>{t.noShootsBody}</p>
          <button className="pencil-button large" onClick={onImport} disabled={importing}>
            {importing ? t.importing : t.importFolder}
          </button>
          <p className="faint">{t.dropHint}</p>
        </section>
      ) : (
        <>
          <div className="library-intro">
            <h1>{t.library}</h1>
            <span className="mono faint">{t.libraryStats(shoots.length, total)}</span>
          </div>
          <ul className="shoot-cards">
            {shoots.map((shoot, index) => (
              <li key={shoot.id} style={{ animationDelay: `${Math.min(index, 12) * 45}ms` }}>
                <button className="shoot-card" onClick={() => onOpen(shoot.id)} title={shoot.root}>
                  <div className="shoot-cover">
                    {shoot.coverPath ? <img src={fileUrl(shoot.coverPath)} alt="" draggable={false} /> : <span />}
                    <span className="shoot-count mono">{shoot.photoCount.toLocaleString()}</span>
                  </div>
                  <div className="shoot-caption">
                    <span className="shoot-title">{shoot.name}</span>
                    <span className="mono faint">{formatSpan(shoot.firstCaptured, shoot.lastCaptured) ?? "—"}</span>
                    {shoot.rawCount > 0 && <span className="mono faint">{t.rawPaired(shoot.rawCount)}</span>}
                  </div>
                </button>
              </li>
            ))}
          </ul>
          <p className="library-foot faint">{t.dropHint}</p>
        </>
      )}
    </div>
  );
}
