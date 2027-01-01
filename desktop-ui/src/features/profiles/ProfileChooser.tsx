import { useEffect, useState, type CSSProperties } from 'react';
import { ArrowLeft, LockKeyhole, Pencil, Plus } from 'lucide-react';
import { Link, useNavigate } from 'react-router-dom';
import { actions, getSnapshot, useSelector, whenSignedIn } from '../../bridge';
import { Avatar } from '../../components/ui';
import { ProfileUnlockDialog } from './PinDialogs';
import { useProfiles } from './profileStore';
import { storeSavedProfiles, type SavedProfiles } from './savedProfiles';
import './profileChooser.css';

export function ProfileChooser({ onSelected, onBack, saved, unlockProfileId }: { onSelected?:()=>void; onBack?:()=>void; saved?: SavedProfiles | null; /** A remembered locked profile: ask for its PIN straight away. */ unlockProfileId?: number | null }) {
  const navigate=useNavigate();
  const {snapshot,refresh}=useProfiles();
  const [editing,setEditing]=useState(false);
  const [hoverColor,setHoverColor]=useState<string|null>(null);
  const session = useSelector((state) => state.session);
  const [lockedProfile, setLockedProfile] = useState<(typeof session.profiles)[number] | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  // Before the backend is ready the saved copy is drawn; a choice made then waits for the live session.
  const live = session.status === 'signedIn' && session.profiles.length > 0;
  const profiles = live || !saved ? session.profiles : saved.profiles;
  useEffect(() => { if (live && saved) void refresh(); }, [live]);
  useEffect(() => {
    if (!live || unlockProfileId == null) return;
    const remembered = session.profiles.find(profile => profile.id === unlockProfileId);
    if (remembered?.locked) setLockedProfile(remembered);
  }, [live, unlockProfileId]);
  async function choose(profile: (typeof session.profiles)[number]) {
    setBusy(true); setError('');
    try {
      await whenSignedIn();
      // The saved copy can be out of date: act on the live profile.
      const current = getSnapshot().session.profiles.find(item => item.id === profile.id);
      if (!current) throw new Error('This profile no longer exists.');
      if (current.locked) { setLockedProfile(current); return; }
      await actions.selectProfile(profile.id); setLockedProfile(null); onSelected?.();
    }
    catch (cause) { setError(cause instanceof Error ? cause.message : 'Could not open this profile.'); }
    finally { setBusy(false); }
  }
  const active=snapshot?.items.find(profile=>profile.id===session.activeProfile)??snapshot?.items[0];
  const color=hoverColor??active?.avatarColorHex??profiles[0]?.color??'#1E88E5';
  const backgroundUrl=active?.backgroundUrl||snapshot?.backgrounds.find(background=>background.id===active?.backgroundId)?.url||(snapshot?undefined:saved?.backgroundUrl);
  useEffect(() => {
    if (!live || !snapshot) return;
    storeSavedProfiles({ backgroundUrl: backgroundUrl ?? null, profiles: session.profiles.map(profile => {
      const record = snapshot.items.find(item => item.id === profile.id);
      return { ...profile, color: record?.avatarColorHex ?? profile.color, avatarUrl: record?.avatarUrl || snapshot.avatars.find(item => item.id === record?.avatarId)?.url || profile.avatarUrl };
    }) });
  }, [live, snapshot, session.profiles, backgroundUrl]);
  const style={'--profile-color':color,...(backgroundUrl?{backgroundImage:`linear-gradient(#00000047,#00000047),url("${backgroundUrl}")`}: {})} as CSSProperties;
  return <main className="profile-picker" style={style}>
    {onBack&&<button className="profile-picker-back" onClick={onBack} aria-label="Back"><ArrowLeft size={24}/></button>}
    <div className="profile-picker-content">
      <img className="profile-picker-wordmark" src="/images/nuvio-slop-wordmark.svg" alt="Nuvio-Slop"/>
      <h1>Who's watching?</h1>
      <div className="profile-picker-row">{profiles.map((profile,index)=>{
        const profileColor=snapshot?.items.find(item=>item.id===profile.id)?.avatarColorHex??profile.color;
        return <button key={profile.id} className="profile-picker-card" style={{'--avatar-color':profileColor,'--profile-delay':`${150+index*80}ms`} as CSSProperties} disabled={busy}
          onMouseEnter={()=>setHoverColor(profileColor)} onMouseLeave={()=>setHoverColor(null)} onFocus={()=>setHoverColor(profileColor)} onBlur={()=>setHoverColor(null)}
          onClick={()=>editing?navigate(`/profiles/${profile.id}/edit`):profile.locked?(setLockedProfile(profile),setError('')):void choose(profile)}>
          <span className="profile-picker-avatar"><Avatar profile={profile} size="lg"/>{editing?<span className="profile-picker-badge edit"><Pencil size={17}/></span>:profile.locked&&<span className="profile-picker-badge"><LockKeyhole size={15}/></span>}</span><strong>{profile.name}</strong>
        </button>;
      })}{(editing||(session.status==='signedIn'&&!profiles.length))&&profiles.length<6&&<Link className="profile-picker-card profile-picker-add" to="/profiles/new"><span className="profile-picker-avatar"><span className="add-avatar"><Plus size={43}/></span></span><strong>Add Profile</strong></Link>}</div>
      {!profiles.length&&<p className="muted">There are no profiles yet.</p>}
      {error&&!lockedProfile&&<p className="form-error" role="alert">{error}</p>}
      <button className={`profile-picker-manage ${editing?'editing':''}`} disabled={busy||!live} onClick={()=>setEditing(value=>!value)}>{editing?'Done':'Manage Profiles'}</button>
    </div>{lockedProfile && <ProfileUnlockDialog profile={lockedProfile} onClose={() => setLockedProfile(null)} onSelected={() => { setLockedProfile(null); onSelected?.(); }} />}</main>;
}
