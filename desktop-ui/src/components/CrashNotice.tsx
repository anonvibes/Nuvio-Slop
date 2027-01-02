import { useEffect, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import './crashNotice.css';

/** Says once that the last run ended badly. It stays on this computer; nothing is sent. */
export function CrashNotice() {
  const [folder, setFolder] = useState('');
  useEffect(() => {
    if (!isTauri()) return;
    void invoke<{ logFolder: string } | null>('take_crash_notice')
      .then(notice => { if (notice?.logFolder) setFolder(notice.logFolder); })
      .catch(() => {});
  }, []);
  if (!folder) return null;
  return <div className="crash-notice" role="alert">
    <strong>Nuvio closed unexpectedly last time</strong>
    <span>Details are in the log folder: {folder}</span>
    <div>
      <button type="button" className="button secondary" onClick={() => { void invoke('open_log_folder').catch(() => {}); }}>Open log folder</button>
      <button type="button" className="button secondary" onClick={() => setFolder('')}>Dismiss</button>
    </div>
  </div>;
}
