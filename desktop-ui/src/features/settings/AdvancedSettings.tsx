import { useEffect, useState } from 'react';
import { ArrowLeft } from 'lucide-react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { Link } from 'react-router-dom';
import { call, refreshFeature, useFeatureSnapshot } from '../../bridge';
import { PageHeader } from '../../components/ui';
import { InlineError } from '../../components/Status';
import { setControllerSoundsEnabled } from '../../gamepad/controllerSounds';
import { setControllerInputEnabled } from '../../gamepad/controllerInput';

type Advanced = {
  discordPresenceEnabled: boolean;
  controllerSoundsEnabled?: boolean;
  controllerInputEnabled?: boolean;
  dnsProvider?: string;
  dnsRestartRequired?: boolean;
};
type ProfilePreference = { rememberLastProfileEnabled: boolean };

function DnsSettings({ savedProvider, restartRequired, busy, save }: {
  savedProvider: string;
  restartRequired: boolean;
  busy: boolean;
  save: (provider: string, customUrl: string) => Promise<boolean>;
}) {
  const [provider, setProvider] = useState(savedProvider);
  const [customUrl, setCustomUrl] = useState('');
  return <section className="settings-section">
    <div className="settings-section-heading"><div><h2>DNS</h2></div></div>
    <form onSubmit={event => {
      event.preventDefault();
      void save(provider, provider === 'custom' ? customUrl : '').then(saved => {
        if (saved) setCustomUrl('');
      });
    }}>
      <div className="settings-control-row">
        <label className="settings-control-copy" htmlFor="dns-provider">
          <strong>DNS provider</strong>
          <span>Used for add-ons, artwork, and supported services. Video playback uses system DNS.</span>
        </label>
        <select className="settings-inline-select" id="dns-provider" value={provider} disabled={busy} onChange={event => setProvider(event.target.value)}>
          <option value="system">System default</option>
          <option value="cloudflare">Cloudflare</option>
          <option value="google">Google</option>
          <option value="quad9">Quad9</option>
          <option value="adguard">AdGuard</option>
          <option value="custom">Custom DNS over HTTPS</option>
        </select>
      </div>
      {provider === 'custom' && <div className="settings-text-row">
        <label>DNS-over-HTTPS URL
          <input type="password" autoComplete="off" spellCheck={false} maxLength={2048}
            placeholder="https://example.com/dns-query" value={customUrl} disabled={busy} required
            onChange={event => setCustomUrl(event.target.value)} />
        </label>
      </div>}
      <div className="settings-control-row">
        <button className="button secondary" disabled={busy || (provider === 'custom' ? !customUrl.trim() : provider === savedProvider)}>
          Save DNS
        </button>
        {restartRequired && <span role="status">Restart Nuvio to apply your DNS setting.</span>}
      </div>
    </form>
  </section>;
}

/** Kept by the desktop shell, not the engine, so it is read and saved on its own. */
function WindowSettings() {
  const [enabled, setEnabled] = useState(false);
  const [busy, setBusy] = useState(true);
  const [message, setMessage] = useState('');
  useEffect(() => {
    void invoke<boolean>('close_to_tray_get').then(setEnabled).catch(() => {}).finally(() => setBusy(false));
  }, []);
  const change = (wanted: boolean) => {
    setBusy(true);
    setMessage('');
    void invoke<boolean>('close_to_tray_set', { enabled: wanted })
      .then(on => { setEnabled(on); if (wanted && !on) setMessage('The tray icon could not be created, so this stays off.'); })
      .catch(() => setMessage('This setting could not be saved.'))
      .finally(() => setBusy(false));
  };
  return <section className="settings-section">
    <div className="settings-section-heading"><div><h2>Window</h2></div></div>
    <div className="settings-control-row"><span className="settings-control-copy"><strong>Close to system tray</strong><span>Keep Nuvio running near the clock when you close its window. Playback is paused. Off by default.</span></span><label className="switch" aria-label="Close to system tray"><input type="checkbox" checked={enabled} disabled={busy} onChange={event => change(event.target.checked)} /><span /></label></div>
    {message && <InlineError message={message} />}
  </section>;
}

export function AdvancedSettingsPage() {
  const snapshot = useFeatureSnapshot<Advanced>('advanced');
  const profilePreference = useFeatureSnapshot<ProfilePreference>('profiles');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [profileBusy, setProfileBusy] = useState(false);
  const [cacheCleared, setCacheCleared] = useState(false);

  useEffect(() => {
    void refreshFeature('advanced').catch(cause => setError(cause instanceof Error ? cause.message : String(cause)));
    void refreshFeature('profiles').catch(cause => setError(cause instanceof Error ? cause.message : String(cause)));
  }, []);

  const run = async (method: string, params: Record<string, unknown> = {}) => {
    setBusy(true);
    setError('');
    try {
      await call(method, params);
      await refreshFeature('advanced');
      if (method === 'advanced.clearContinueWatchingCache') setCacheCleared(true);
      return true;
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };

  return <div className="page settings-page">
    <Link to="/settings?category=advanced" className="back-button"><ArrowLeft size={15} /> Settings</Link>
    <PageHeader title="Advanced" />
    {error && <InlineError message={error} />}
    {!snapshot && !error && <p>Loading settings…</p>}
    {snapshot && <>
      {snapshot.dnsProvider && <DnsSettings key={snapshot.dnsProvider} savedProvider={snapshot.dnsProvider}
        restartRequired={snapshot.dnsRestartRequired ?? false} busy={busy}
        save={(provider, customUrl) => run('advanced.setDns', { provider, customUrl })} />}
      {profilePreference && <section className="settings-section">
        <div className="settings-section-heading"><div><h2>Startup</h2></div></div>
        <div className="settings-control-row"><span className="settings-control-copy"><strong>Remember Last Profile</strong><span>Open the last selected profile at startup. A locked profile still asks for its PIN.</span></span><label className="switch" aria-label="Remember Last Profile"><input type="checkbox" checked={profilePreference.rememberLastProfileEnabled} disabled={profileBusy} onChange={event => { setProfileBusy(true); void call('profiles.rememberLast.set', { enabled: event.target.checked }).then(() => refreshFeature('profiles')).catch(cause => setError(cause instanceof Error ? cause.message : String(cause))).finally(() => setProfileBusy(false)); }} /><span /></label></div>
      </section>}
      <section className="settings-section">
        <div className="settings-section-heading"><div><h2>Navigation</h2></div></div>
        <div className="settings-control-row"><span className="settings-control-copy"><strong>Controller Input</strong><span>Use a gamepad to navigate and control playback. Turn this off if another app maps your controller to keyboard shortcuts.</span></span><label className="switch" aria-label="Controller Input"><input type="checkbox" checked={snapshot.controllerInputEnabled ?? true} disabled={busy} onChange={event => { const enabled = event.target.checked; setControllerInputEnabled(enabled); void run('advanced.setControllerInput', { enabled }).then(saved => { if (!saved) setControllerInputEnabled(!enabled); }); }} /><span /></label></div>
        <div className="settings-control-row"><span className="settings-control-copy"><strong>Controller &amp; Keyboard Sounds</strong><span>Play audio feedback during keyboard and controller navigation.</span></span><label className="switch" aria-label="Controller & Keyboard Sounds"><input type="checkbox" checked={snapshot.controllerSoundsEnabled ?? true} disabled={busy} onChange={event => { setControllerSoundsEnabled(event.target.checked); void run('advanced.setControllerSounds', { enabled: event.target.checked }); }} /><span /></label></div>
      </section>
      {isTauri() && <WindowSettings />}
      <section className="settings-section">
        <div className="settings-section-heading"><div><h2>Discord</h2></div></div>
        <div className="settings-control-row"><span className="settings-control-copy"><strong>Discord Rich Presence</strong><span>Show what you're browsing or watching on your Discord profile. Off by default.</span></span><label className="switch" aria-label="Discord Rich Presence"><input type="checkbox" checked={snapshot.discordPresenceEnabled} disabled={busy} onChange={event => void run('advanced.setDiscordPresence', { enabled: event.target.checked })} /><span /></label></div>
      </section>
      <section className="settings-section">
        <div className="settings-section-heading"><div><h2>Cache</h2></div></div>
        <button className="button secondary settings-cache-action" disabled={busy || cacheCleared} onClick={() => void run('advanced.clearContinueWatchingCache')}><span className="settings-control-copy"><strong>{cacheCleared ? 'Cache cleared' : 'Clear Continue Watching Cache'}</strong><small>{cacheCleared ? 'Continue Watching data and watch progress have been refreshed.' : 'Remove cached Continue Watching data and refresh watch progress.'}</small></span><span>{cacheCleared ? 'Done' : 'Clear'}</span></button>
      </section>
    </>}
  </div>;
}
