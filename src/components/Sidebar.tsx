import type { Shoot } from "../api";
import { t } from "../strings";

interface SidebarProps {
  shoots: Shoot[];
  currentId: string | null;
  importing: boolean;
  onImport: () => void;
  onOpen: (shootId: string) => void;
}

export function Sidebar({ shoots, currentId, importing, onImport, onOpen }: SidebarProps) {
  return (
    <aside className="sidebar">
      <div className="brand">{t.appName}</div>
      <button className="primary-button" onClick={onImport} disabled={importing}>
        {importing ? t.importing : t.importFolder}
      </button>
      <h2 className="section-title">{t.shoots}</h2>
      {shoots.length === 0 ? (
        <p className="muted small">{t.noShoots}</p>
      ) : (
        <ul className="shoot-list">
          {shoots.map((shoot) => (
            <li key={shoot.id}>
              <button
                className={shoot.id === currentId ? "shoot-item active" : "shoot-item"}
                onClick={() => onOpen(shoot.id)}
                title={shoot.root}
              >
                <span className="shoot-name">{shoot.name}</span>
                <span className="shoot-meta">
                  {t.photos(shoot.photoCount)}
                  {shoot.rawCount > 0 && ` · ${t.withRaw(shoot.rawCount)}`}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </aside>
  );
}
