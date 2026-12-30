import type { ReactNode } from 'react';
import { CircleUserRound } from 'lucide-react';
import type { Profile } from '../generated/contract';
import { useFeatureSnapshot } from '../bridge';
import type { ProfilesSnapshot } from '../features/profiles/profileStore';

export function Avatar({ profile, size = 'md' }: { profile?: Profile; size?: 'sm' | 'md' | 'lg' }) {
  const profiles = useFeatureSnapshot<ProfilesSnapshot>('profiles');
  const record = profiles?.items.find(item => item.id === profile?.id);
  const avatarUrl = record?.avatarUrl || profiles?.avatars.find(item => item.id === record?.avatarId)?.url || profile?.avatarUrl;
  if (avatarUrl) return <img className={`avatar ${size}`} src={avatarUrl} alt="" />;
  return <span className={`avatar placeholder ${size}`} style={{ background: profile?.color ?? '#32343a' }}>{profile ? profile.name.slice(0, 1).toUpperCase() : <CircleUserRound size={size === 'sm' ? 15 : 19} />}</span>;
}

export function PageHeader({ title, subtitle, action }: { title: string; subtitle?: string; action?: ReactNode }) {
  return <div className="page-heading"><div><h1>{title}</h1>{subtitle && <p>{subtitle}</p>}</div>{action}</div>;
}
