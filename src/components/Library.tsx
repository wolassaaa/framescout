import { fileUrl, inDemo, type Shoot } from "../api";
import { formatSpan } from "../lib/format";
import { t } from "../strings";

interface LibraryProps {
  shoots: Shoot[];
  importing: boolean;
  onImport: () => void;
  onOpen: (shootId: string) => void;
}

export function Library({ shoots, importing, onImport, onOpen }: LibraryProps) {
  const total = shoots.reduce((sum, shoot) => sum + shoot.photoCount, 0);

  return (
    <div className="library">
      <header className="library-head">
        <div className="wordmark">
          Frame<em>Scout</em>
          {inDemo && <span className="demo-badge">{t.demoBadge}</span>}
        </div>
        <button className="pencil-button" onClick={onImport} disabled={importing || inDemo}>
          <span aria-hidden className="plus">＋</span>
          {importing ? t.importing : t.importFolder}
        </button>
      </header>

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
