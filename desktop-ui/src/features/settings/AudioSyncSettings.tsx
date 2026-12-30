export type AudioSyncPreferences = {
  enabled: boolean;
  samplingMode: 'LOW' | 'HIGH';
  model: { supported: boolean; sizeMb: number; downloaded: boolean; downloading: boolean; percent: number; failed: boolean };
};

// Extra data per title, from the limits in Kotlin's SpotAudioSyncEngine.
const SAMPLING_TEXT = {
  LOW: 'Listens ahead to a few dialogue scenes, using up to about 75 MB of extra data per title.',
  HIGH: 'Listens ahead to more scenes for a faster result: usually about 150 MB of extra data per title (never more than 400 MB), and more processing power.',
};

export function AudioSyncSettings({ preferences, autoSyncEnabled, onChange, onModel }: {
  preferences: AudioSyncPreferences;
  autoSyncEnabled: boolean;
  onChange: (key: string, value: unknown) => void;
  onModel: (action: 'download' | 'cancel' | 'delete') => void;
}) {
  const { enabled, samplingMode, model } = preferences;
  const active = autoSyncEnabled && enabled;
  // A downloaded or downloading model stays listed, so it can be removed with the switch off.
  const showModel = model.supported && (active || model.downloaded || model.downloading);
  const action = model.downloading ? 'cancel' : model.downloaded ? 'delete' : 'download';
  return <>
    <div className="settings-control-row"><span className="settings-control-copy"><strong>Sync subtitles to the audio</strong><span>When auto sync finds no reliable match, listen to the dialogue and time the subtitles to it. The player's subtitle panel shows how it is going. Needs Subtitle auto sync. Cannot work on live streams or videos under a minute; the subtitle panel says when it cannot use a video.</span></span>
      <label className="switch"><input aria-label="Sync subtitles to the audio" type="checkbox" checked={enabled} disabled={!autoSyncEnabled} onChange={event => onChange('audioSyncEnabled', event.target.checked)} /><span /></label>
    </div>
    {active && <button type="button" className="settings-control-row settings-cycle-row" aria-label="Audio sampling" onClick={() => onChange('audioSyncSamplingMode', samplingMode === 'LOW' ? 'HIGH' : 'LOW')}>
      <span className="settings-control-copy"><strong>Audio sampling: {samplingMode === 'LOW' ? 'Low' : 'High'}</strong><span>{SAMPLING_TEXT[samplingMode]} Click to change.</span></span>
    </button>}
    {showModel && <div className="settings-control-row">
      <span className="settings-control-copy"><strong>English speech model ({model.sizeMb} MB download)</strong><span role="status">{
        model.downloading ? `Downloading… ${model.percent}%`
          : model.downloaded ? 'Downloaded. If playback struggles, delete it: syncing still works without it.'
            : model.failed ? 'The download failed. You can try again. Syncing still works without it.'
              : 'Optional. Recognises English speech, for faster and more accurate syncing. Uses more processing power and memory.'
      }</span>{model.downloading && <progress max={100} value={model.percent} aria-label="Speech model download" />}</span>
      <button type="button" className="button secondary" aria-label={`${action === 'cancel' ? 'Cancel' : action === 'delete' ? 'Delete' : 'Download'} speech model`} onClick={() => onModel(action)}>{action === 'cancel' ? 'Cancel' : action === 'delete' ? 'Delete' : 'Download'}</button>
    </div>}
  </>;
}
