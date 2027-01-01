import type { ReactNode, CSSProperties, HTMLAttributes } from 'react';
import { Lock, Menu } from 'lucide-react';
import './reorderableSettings.css';

/** Shared Kotlin HomescreenCatalogRow / MetaSectionRow presentation. */
export function ReorderableSettingsRow({ rowKey, title, description, status, enabled, busy = false, pinned = false, expanded, onExpand, onToggle, onPinned, onKeyboardMove, children, align = 'top', pointer }: {
  rowKey: string; title: string; description: string; status: ReactNode; enabled: boolean;
  busy?: boolean; pinned?: boolean; expanded?: boolean; onExpand?: () => void;
  onToggle: (enabled: boolean) => void; onPinned?: () => void;
  onKeyboardMove: (direction: number) => void; children?: ReactNode; align?: 'top' | 'center';
  pointer?: { handle: HTMLAttributes<HTMLButtonElement>; style?: CSSProperties; active: boolean };
}) {
  const copy = <><strong>{title}</strong><span>{description}</span><small>{status}</small></>;
  return <article data-settings-row-key={rowKey} style={pointer?.style} className={`settings-reorder-row${pointer?.active ? ' dragging' : ''}`}>
    <div className={`settings-reorder-summary align-${align}`}>
      {onExpand ? <button type="button" className="settings-reorder-copy home-catalog-info" aria-expanded={expanded} onClick={onExpand}>{copy}</button> : <div className="settings-reorder-copy">{copy}</div>}
      <div className="settings-reorder-actions">
        <label className="switch"><input type="checkbox" aria-label={`Show ${title}`} checked={enabled} disabled={busy} onChange={event => onToggle(event.target.checked)} /><span /></label>
        <button type="button" {...pointer?.handle} className="settings-reorder-handle" aria-label={`${pinned ? 'Pinned' : 'Reorder'} ${title}`} title={pinned ? 'Pinned' : 'Reorder (drag or use arrow keys)'} disabled={busy} draggable={false} onClick={pinned ? onPinned : undefined} onKeyDown={event => {
          if (pinned || busy || !['ArrowUp', 'ArrowDown'].includes(event.key)) return;
          event.preventDefault(); onKeyboardMove(event.key === 'ArrowUp' ? -1 : 1);
        }}>{pinned ? <Lock size={24} /> : <Menu size={24} />}</button>
      </div>
    </div>
    {children && <div className="settings-reorder-detail">{children}</div>}
  </article>;
}
