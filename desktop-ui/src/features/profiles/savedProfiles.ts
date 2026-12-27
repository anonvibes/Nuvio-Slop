import type { Profile } from '../../generated/contract';

/**
 * The profile screen as it last looked, so it can be drawn before the backend is ready.
 * Display only: names, colours and pictures. Every choice still goes through the backend,
 * which checks that the profile exists and checks its PIN.
 */
export type SavedProfiles = { profiles: Profile[]; backgroundUrl: string | null };

const KEY = 'nuvio.savedProfiles.v1';

export function loadSavedProfiles(): SavedProfiles | null {
  try {
    const value = JSON.parse(localStorage.getItem(KEY) ?? 'null') as SavedProfiles | null;
    if (!value || !Array.isArray(value.profiles)) return null;
    const usable = value.profiles.every(profile => typeof profile?.id === 'number' && typeof profile.name === 'string');
    // A single unlocked profile opens by itself, so there is no screen to show early.
    return usable && (value.profiles.length > 1 || value.profiles[0]?.locked) ? value : null;
  } catch { return null; }
}

export function storeSavedProfiles(value: SavedProfiles) {
  try { localStorage.setItem(KEY, JSON.stringify(value)); } catch { /* The screen then waits as before. */ }
}

export function clearSavedProfiles() {
  try { localStorage.removeItem(KEY); } catch { /* Nothing saved. */ }
}
