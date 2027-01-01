type PlaybackRouteItem = {
  parentMetaType: string; parentMetaId: string; videoId: string;
  title?: string | null; poster?: string | null; background?: string | null; logo?: string | null;
  seasonNumber?: number | null; episodeNumber?: number | null;
  episodeTitle?: string | null; episodeThumbnail?: string | null;
  resumePositionMs?: number | null; resumeProgressFraction?: number | null;
};

/** The stream page address for a title or episode. */
export function playbackRoute(item: PlaybackRouteItem, mode: 'resume' | 'manual' | 'beginning') {
  const path = `/details/${encodeURIComponent(item.parentMetaType)}/${encodeURIComponent(item.parentMetaId)}/streams/${encodeURIComponent(item.videoId)}`;
  const query = new URLSearchParams();
  if (mode === 'manual') query.set('manual', '1');
  if (mode === 'beginning') query.set('fromStart', '1');
  else {
    if (item.resumePositionMs != null && item.resumePositionMs > 0) query.set('resumeMs', String(item.resumePositionMs));
    if (item.resumeProgressFraction != null && item.resumeProgressFraction > 0) query.set('resumeProgress', String(item.resumeProgressFraction));
  }
  for (const [key, value] of Object.entries({
    title: item.title, poster: item.poster, background: item.background, logo: item.logo,
    episodeTitle: item.episodeTitle, episodeThumbnail: item.episodeThumbnail,
    seasonNumber: item.seasonNumber, episodeNumber: item.episodeNumber,
  })) if (value != null && value !== '') query.set(key, String(value));
  return `${path}?${query.toString()}`;
}
