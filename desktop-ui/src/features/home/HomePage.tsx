import { HoverTrailer } from '../../components/HoverTrailer';
import { rememberTitle, type TitleHint } from '../details/titleHints';
import { useDataSaverEnabled } from '../../features/downloads/useDataSaverEnabled';
import { useTabActive } from '../../navigation/tabActivity';
import { useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch, type RefObject, type SetStateAction } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { CheckCircle2, Compass, MoreHorizontal, RotateCcw, Shuffle, Trash2, Info, Play } from 'lucide-react';
import { actions, call, refreshFeature, useFeatureSnapshot, useSelector } from '../../bridge';
import { useTabActivated } from '../../navigation/tabActivity';
import { EmptyState } from '../../components/EmptyState';
import { InlineError } from '../../components/Status';
import { HorizontalRail } from '../../components/HorizontalRail';
import { HomeCollections } from '../collections/CollectionsPages';
import { FullscreenButton } from '../../components/FullscreenButton';
import { PartyButton } from '../party/PartyButton';
import type { AppearanceSnapshot } from '../settings/appearanceStore';
import { HomeActionDialog } from './HomeActionDialog';
import { ContinueActionHost, ContinueActionPortal, useContinueActionHost } from './ContinueActionHost';
import { ASH_DURATION_MS } from '../../components/ashMotion';
import { useCardHold } from '../../components/useCardHold';
import { PosterLoadingCard } from '../../components/PosterLoadingCard';
import { HomeVisibility } from './homeVisibility';
import { useViewportSize } from '../../useViewportSize';
import { HeroBackdrop } from './HeroBackdrop';
import { HeroTitle } from './HeroTitle';
import { ImdbRating } from '../../components/ImdbRating';
import '../../theme/cardDepth.css';
import { depthActive, depthVars } from '../../theme/cardDepth';
import { rectOf, type SourceRect } from '../../components/sourceLift';
import { useDisintegratingRemoval } from '../../components/disintegration';
import { usePlacementFlip } from '../../components/placementFlip';
import '../../components/disintegration.css';
import './home.css';
import './homeParity.css';

type HomeExtras = {
  source: string;
  continueWatching: ContinueItem[];
  upcoming: ContinueItem[];
  preferences: {
    isVisible: boolean; style: string; upNextFromFurthestEpisode: boolean;
    useEpisodeThumbnails: boolean; showUnairedNextUp: boolean; blurNextUp: boolean;
    showResumePromptOnLaunch: boolean; sortMode: string; clickAction?: string;
  };
};
type ContinueItem = {
  parentMetaId: string; parentMetaType: string; videoId: string; title: string; subtitle: string;
  imageUrl?: string | null; poster?: string | null; background?: string | null; logo?: string | null;
  seasonNumber?: number | null; episodeNumber?: number | null; episodeTitle?: string | null;
  episodeThumbnail?: string | null; pauseDescription?: string | null; isNextUp?: boolean; shufflePlayback?: boolean;
  isReleaseAlert?: boolean; isNewSeasonRelease?: boolean;
  nextUpSeedSeasonNumber?: number | null; nextUpSeedEpisodeNumber?: number | null; nextUpSeedUpdatedEpochMs?: number;
  resumePositionMs: number; durationMs: number; progressFraction: number; progressPercent?: number;
  released?: string | null; canMarkWatched?: boolean; lastUpdatedEpochMs?: number; providerName?: string | null;
};

const isCloudItem = (item: { parentMetaType: string }) => item.parentMetaType.toLowerCase() === 'cloud';
const homeViewPositions=new Map<string,{scrollTop:number;heroIndex:number}>();
const consumedHomeScrollResets=new Set<string>();
// Mirrors HOME_HERO_ITEM_LIMIT in HomeRepository.
export function HomePage() {
  const home = useSelector((current) => current.home);
  const addons = useSelector((current) => current.addons) ?? [];
  const addonsReady = useSelector((current) => current.addonsReady);
  const location = useLocation();
  const navigate = useNavigate();
  const appearance = useFeatureSnapshot<AppearanceSnapshot>('appearance');
  const profileId = useSelector((current) => current.session.activeProfile);
  const extras = useFeatureSnapshot<HomeExtras>('homeExtras');
  // Kotlin owns source selection, release filtering and collection fallback.
  // An empty hero is intentional; shelves may belong to unselected catalogs.
  // Paint the first usable Kotlin selection immediately, then hold it steady
  // while other catalogs/pages load. Keep its first title when settling so
  // startup does not replace artwork that has just finished decoding.
  const [featuredSnapshot, setFeaturedSnapshot] = useState({ profileId, source: home.hero, items: home.hero ?? [] });
  if (featuredSnapshot.profileId !== profileId) {
    setFeaturedSnapshot({ profileId, source: home.hero, items: home.hero ?? [] });
  } else if (featuredSnapshot.source !== home.hero && home.loading && featuredSnapshot.items.length) {
    const byKey = new Map((home.hero ?? []).map(item => [`${item.type}:${item.id}`, item]));
    setFeaturedSnapshot({ ...featuredSnapshot, source: home.hero, items: featuredSnapshot.items.map(item => byKey.get(`${item.type}:${item.id}`) ?? item) });
  } else if (featuredSnapshot.source !== home.hero) {
    const items = home.hero ?? [];
    const first = featuredSnapshot.items[0];
    const retained = first && items.find(item => item.type === first.type && item.id === first.id);
    setFeaturedSnapshot({ profileId, source: home.hero, items: retained ? [retained, ...items.filter(item => item !== retained)] : items });
  }
  const heroItems = (featuredSnapshot.profileId === profileId ? featuredSnapshot.items : []);
  const viewKey=String(profileId??'default');
  const [heroIndex, setHeroIndex] = useState(()=>homeViewPositions.get(viewKey)?.heroIndex??0);
  const heroIndexRef=useRef(heroIndex);heroIndexRef.current=heroIndex;
  const resetHomeScroll=(location.state as {resetHomeScroll?:boolean}|null)?.resetHomeScroll===true&&!consumedHomeScrollResets.has(location.key);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [extrasSnapshotState, setExtrasSnapshotState] = useState<{ profileId: number | null; settled: boolean }>({ profileId: null, settled: false });
  const generation = useRef(0);
  const heroDrag = useRef<{ startX: number; dx: number; dragging: boolean; prevX: number; prevT: number; lastX: number; lastT: number } | null>(null);
  const heroBgRef = useRef<HTMLDivElement>(null);
  const heroCopyRef = useRef<HTMLDivElement>(null);
  const heroSuppressedClick = useRef(false);
  const applyHeroDrag = (dx: number, settling: boolean) => {
    for (const node of [heroBgRef.current, heroCopyRef.current]) {
      if (!node) continue;
      node.style.transition = settling ? 'transform 220ms cubic-bezier(0.2, 0, 0, 1)' : 'none';
      node.style.transform = dx === 0 ? '' : `translateX(${dx}px)`;
    }
  };
  const hero = heroItems.length ? heroItems[heroIndex % heroItems.length] : undefined;
  const heroKey = JSON.stringify([profileId, hero?.type, hero?.id, hero?.background]);
  const [settledHero, setSettledHero] = useState<string | null>(null);
  const onHeroSettled = useCallback(() => setSettledHero(heroKey), [heroKey]);
  const preferences = extras?.preferences;
  const heroElement=useRef<HTMLElement>(null);
  const [heroActive,setHeroActive]=useState(true);
  const [heroDragging,setHeroDragging]=useState(false);
  const [heroTrailerOn,setHeroTrailerOn]=useState(false);
  const viewportHost = useRef<HTMLDivElement>(null);
  const attachViewportHost = useCallback((element: HTMLDivElement | null) => {
    viewportHost.current = element;
    // Child layout effects run before this parent host ref is attached.
    // Initialize here so the first hero has dimensions without a resize.
    if (element) applyHomeViewportMetrics(element, window.innerWidth, window.innerHeight);
  }, []);
  useEffect(()=>{const element=heroElement.current;if(!element||typeof IntersectionObserver==='undefined')return;const observer=new IntersectionObserver(([entry])=>setHeroActive(entry.isIntersecting));observer.observe(element);return ()=>observer.disconnect();},[heroItems.length]);
  // Keep the starting item stable when catalogs update underneath the pager.
  useEffect(()=>{setHeroIndex(current=>heroItems.length?current%heroItems.length:0);},[heroItems.length]);
  // Decode the current and adjacent artwork deliberately: the pager never
  // shows a blank frame, without eagerly loading the whole catalog.
  useEffect(()=>{
    if(!heroItems.length)return;
    for(const offset of [0,1,heroItems.length-1]){
      const item=heroItems[(heroIndex+offset+heroItems.length)%heroItems.length];
      for(const url of [item.background,item.logo]){
        if(!url)continue;
        const probe=new Image();
        probe.decoding='async';
        probe.src=url;
      }
    }
  },[heroIndex,heroItems.length]);
  useEffect(() => { const position = homeViewPositions.get(viewKey); homeViewPositions.set(viewKey, { scrollTop: position?.scrollTop ?? 0, heroIndex }); }, [viewKey, heroIndex]);
  const heroStyle={'--home-poster-width':`${Math.round((appearance?.cardStyle.widthDp??126)*1.4)*1.08}px`,'--home-cw-width':`${Math.round((appearance?.cardStyle.widthDp??126)*1.4)*180/110*1.2*1.08}px`} as CSSProperties;

  useEffect(() => {
    const current = ++generation.current;
    setExtrasSnapshotState({ profileId, settled: false });
    // Render the locally available progress entries immediately. Resolving
    // Next Up requires remote metadata and can take much longer, so enrich in
    // the background after the initial Continue Watching snapshot is applied.
    void refreshFeature<HomeExtras>('homeExtras', 'home.extras.snapshot')
      .then(() => {
        if (generation.current === current) setExtrasSnapshotState({ profileId, settled: true });
        if (generation.current === current) return refreshFeature<HomeExtras>('homeExtras', 'home.extras.refresh');
        return undefined;
      })
      .catch(() => { if (generation.current === current) setExtrasSnapshotState({ profileId, settled: true }); });
    void refreshFeature('homeWatched', 'details.watched.snapshot').catch(() => {});
    return () => { if (generation.current === current) generation.current++; };
  }, [profileId]);
  // Home is a retained tab, so it does not remount after the player closes. Progress saved by the player
  // (an episode finishing) only becomes an Up Next card once the bridge recomputes it.
  useTabActivated(() => {
    void refreshFeature<HomeExtras>('homeExtras', 'home.extras.snapshot')
      .then(() => refreshFeature<HomeExtras>('homeExtras', 'home.extras.refresh'))
      .catch(() => {});
  });
  useEffect(() => { setHeroIndex(homeViewPositions.get(viewKey)?.heroIndex??0); }, [viewKey]);

  const moveHero = (direction: number) => setHeroIndex((current) => (current + direction + heroItems.length) % heroItems.length);
  const openTitle = (type: string, id: string, hint?: TitleHint) => { if (hint) rememberTitle(type, id, hint); navigate(`/details/${encodeURIComponent(type)}/${encodeURIComponent(id)}`); };
  const playbackRoute = (item: ContinueItem, mode: 'resume' | 'manual' | 'beginning') => {
    const path = `/details/${encodeURIComponent(item.parentMetaType)}/${encodeURIComponent(item.parentMetaId)}/streams/${encodeURIComponent(item.videoId)}`;
    const query = new URLSearchParams();
    if (mode === 'manual') query.set('manual', '1');
    if (mode === 'beginning') query.set('fromStart', '1');
    else if (item.resumePositionMs > 0) query.set('resumeMs', String(item.resumePositionMs));
    for (const [key, value] of Object.entries({
      title: item.title, poster: item.poster, background: item.background, logo: item.logo,
      episodeTitle: item.episodeTitle, episodeThumbnail: item.episodeThumbnail,
      seasonNumber: item.seasonNumber, episodeNumber: item.episodeNumber,
    })) if (value != null && value !== '') query.set(key, String(value));
    return `${path}?${query.toString()}`;
  };
  const playCloud = (item: ContinueItem, fromStart: boolean) => { void runAction(item.videoId, 'cloud.play', { itemKey: item.parentMetaId, videoId: item.videoId, startFromBeginning: fromStart }).catch(() => {}); };
  const resume = (item: ContinueItem) => isCloudItem(item) ? playCloud(item, false) : navigate(playbackRoute(item, 'resume'));
  // Kotlin onContinueWatchingClick: the "On Select" preference may open details
  // instead; cloud library items always resume.
  const selectContinueItem = (item: ContinueItem) => {
    if (!isCloudItem(item) && continueClickOpensDetails(preferences?.clickAction, item)) openTitle(item.parentMetaType, item.parentMetaId, { name: item.title, logo: item.logo, background: item.background });
    else resume(item);
  };
  const playManually = (item: ContinueItem) => navigate(playbackRoute(item, 'manual'));
  const runAction = async (key: string, method: string, params: Record<string, unknown>) => {
    const ticket = generation.current;
    setActionError(null); setBusyKey(key);
    try {
      await call(method, params);
      if (ticket === generation.current) await refreshFeature<HomeExtras>('homeExtras', 'home.extras.snapshot');
    } catch (error) {
      if (ticket === generation.current) setActionError(error instanceof Error ? error.message : String(error));
      throw error;
    } finally { if (ticket === generation.current) setBusyKey(null); }
  };
  const inProgress: ContinueItem[] = extras?.continueWatching ?? home.continueWatching?.map((item): ContinueItem => ({
    parentMetaId: item.id, parentMetaType: item.type, videoId: item.id, title: item.name, subtitle: '',
    imageUrl: item.background ?? item.poster, poster: item.poster, background: item.background,
    resumePositionMs: 0, durationMs: 0, progressFraction: 0,
  })) ?? [];
  const seen=new Set<string>();
  // A half-watched episode stays unless a later-watched episode produced the show's Up Next card;
  // a new release date alone does not replace it.
  const startedAt=new Map(inProgress.map(item=>[item.parentMetaId,item.lastUpdatedEpochMs??0]));
  const nextUps=(extras?.upcoming??[]).filter(item=>!startedAt.has(item.parentMetaId)||(item.nextUpSeedUpdatedEpochMs??item.lastUpdatedEpochMs??0)>startedAt.get(item.parentMetaId)!);
  const candidates=[...inProgress,...nextUps].sort((a,b)=>(b.lastUpdatedEpochMs??0)-(a.lastUpdatedEpochMs??0)||Number(!b.isNextUp)-Number(!a.isNextUp)).filter(item=>{if(seen.has(item.parentMetaId))return false;seen.add(item.parentMetaId);return true;});
  const isUpcoming=(item:ContinueItem)=>preferences?.sortMode.toLowerCase()==='split_upcoming' && !!item.released && new Date(item.released).getTime()>Date.now();
  const continueItems=candidates.filter(item=>!isUpcoming(item));
  if(preferences?.sortMode.toLowerCase()==='streaming_style')continueItems.sort((a,b)=>{const future=(item:ContinueItem)=>!!item.isNextUp&&!!item.released&&new Date(item.released).getTime()>Date.now();return Number(future(a))-Number(future(b))||(future(a)&&future(b)?(a.released??'').localeCompare(b.released??''):0);});
  const upcoming=candidates.filter(isUpcoming).sort((a,b)=>(a.released??'').localeCompare(b.released??''));
  // Once the local snapshot settles, remote sync and Next Up enrichment must
  // not hide saved progress behind an indefinite loading state.
  const continueWatchingLoading = !extrasSnapshotState.settled || extrasSnapshotState.profileId !== profileId;
  const continueWatchingVisible = preferences?.isVisible ?? true;
  const homeEmpty = !home.loading && !home.error && !home.shelves.length && !hero;
  // An empty catalog snapshot is provisional until the profile's addons are
  // confirmed: an enabled addon whose manifest is still resolving means
  // catalogs may still arrive. Show the card shimmer until then so startup
  // goes straight to the loading animation instead of flashing the
  // "install an addon" empty state for a second.
  const addonsSettled = addonsReady && !addons.some((addon) => addon.enabled && addon.refreshing);
  const showHomeEmpty = homeEmpty && addonsSettled;
  // A profile switch can stream shelves in before the featured hero resolves.
  // Keep a hero-sized shimmer in that gap so the featured area does not sit
  // blank for a moment and then pop in.
  const heroEnabled = appearance?.home.heroEnabled !== false;
  const heroLoading = heroEnabled && !hero && home.loading;
  const showFullSkeleton = (home.loading && !home.shelves.length) || (homeEmpty && !showHomeEmpty);
  const cwRemoval = useDisintegratingRemoval(continueItems, (entry) => `${entry.parentMetaId}:${entry.videoId}`, profileId, ASH_DURATION_MS);
  const upcomingRemoval = useDisintegratingRemoval(upcoming, (entry) => `${entry.parentMetaId}:next:${entry.videoId}`, profileId, ASH_DURATION_MS);
  const cwRailRef = useRef<HTMLDivElement>(null);
  const upcomingRailRef = useRef<HTMLDivElement>(null);
  usePlacementFlip(cwRailRef, true, JSON.stringify([showFullSkeleton, continueWatchingLoading, continueWatchingVisible, preferences?.style, cwRemoval.visible.map(item => `${item.parentMetaId}:${item.videoId}`)]));
  usePlacementFlip(upcomingRailRef, true, JSON.stringify([showFullSkeleton, continueWatchingVisible, preferences?.style, upcomingRemoval.visible.map(item => `${item.parentMetaId}:next:${item.videoId}`)]));

  return <ContinueActionHost scope={profileId}><div ref={attachViewportHost} className="home-page" style={heroStyle}>
    <HomeViewportMetrics host={viewportHost} />
    <HomeActivity viewKey={viewKey} locationKey={location.key} resetScroll={resetHomeScroll} heroIndexRef={heroIndexRef} heroIndex={heroIndex} heroKey={heroKey} settledHero={settledHero} heroActive={heroActive} heroDragging={heroDragging||heroTrailerOn} heroCount={heroItems.length} setHeroIndex={setHeroIndex} onError={setActionError} />
    {hero && appearance?.home.heroEnabled!==false && <section ref={heroElement} className="home-hero" tabIndex={0} aria-label="Featured titles" aria-roledescription="carousel" onKeyDown={event=>{if(event.key==='ArrowRight'){event.preventDefault();moveHero(1);}if(event.key==='ArrowLeft'){event.preventDefault();moveHero(-1);}}}
      onClickCapture={event=>{if(heroSuppressedClick.current){heroSuppressedClick.current=false;event.preventDefault();event.stopPropagation();}}}
      onPointerDown={event=>{heroSuppressedClick.current=false;if(event.button!==0||(event.target as HTMLElement).closest('button'))return;const now=performance.now();heroDrag.current={startX:event.clientX,dx:0,dragging:false,prevX:event.clientX,prevT:now,lastX:event.clientX,lastT:now};setHeroDragging(true);try{event.currentTarget.setPointerCapture(event.pointerId);}catch{/* noop */}}}
      onPointerMove={event=>{const drag=heroDrag.current;if(!drag)return;const now=performance.now();drag.dx=event.clientX-drag.startX;drag.prevX=drag.lastX;drag.prevT=drag.lastT;drag.lastX=event.clientX;drag.lastT=now;if(!drag.dragging&&Math.abs(drag.dx)>8)drag.dragging=true;if(drag.dragging)applyHeroDrag(drag.dx,false);}}
      onPointerUp={event=>{const drag=heroDrag.current;heroDrag.current=null;setHeroDragging(false);if(!drag||!drag.dragging){applyHeroDrag(0,true);return;}const width=event.currentTarget.clientWidth||1;const dt=Math.max(1,performance.now()-drag.prevT);const velocity=(event.clientX-drag.prevX)/dt;const fling=Math.abs(drag.dx)<24?0:velocity<-0.5?1:velocity>0.5?-1:0;const advance=drag.dx<-Math.max(60,width*0.15)||fling===1?1:drag.dx>Math.max(60,width*0.15)||fling===-1?-1:0;if(advance!==0){heroSuppressedClick.current=true;applyHeroDrag(0,true);moveHero(advance);}else applyHeroDrag(0,true);}}
      onPointerCancel={()=>{heroDrag.current=null;setHeroDragging(false);applyHeroDrag(0,true);}}>
      <HeroBackdrop key={`${hero.type}:${hero.id}`} elementRef={heroBgRef} url={hero.background} onSettled={onHeroSettled} />
      <HeroTrailer key={`trailer:${hero.type}:${hero.id}`} host={heroElement} type={hero.type} id={hero.id} blocked={heroDragging||!heroActive} onActiveChange={setHeroTrailerOn} />
      <div className="home-hero-top-fade"/><div className="home-hero-side-fade"/><div className="home-hero-bottom-fade"/>
      <div key={`copy:${hero.id}`} ref={heroCopyRef} className="home-hero-copy">
        <HeroTitle key={`${hero.type}:${hero.id}`} url={hero.logo} name={hero.name} onOpen={() => openTitle(hero.type,hero.id,hero)} />
        <div className="hero-genres">{hero.genres.slice(0,3).join(' \u2022 ')||hero.type.replace(/^./,letter=>letter.toUpperCase())}</div>
        <div className="hero-metadata">{[hero.releaseInfo, hero.runtime, hero.status, hero.ageRating, hero.language].filter(Boolean).map((value, index) => <span key={index}>{value}</span>)}{hero.rating && <ImdbRating rating={hero.rating} />}{hero.externalRatings?.map(rating => <span key={rating.source}>{rating.source} {rating.value}</span>)}</div>
        {hero.description&&<p className="hero-description">{hero.description}</p>}
        <button className="hero-details-button" onClick={()=>openTitle(hero.type,hero.id,hero)}>View Details</button>
      </div>
      {heroItems.length>1&&<div className="home-hero-dots">{heroItems.map((item,index)=><button key={`${item.type}:${item.id}`} aria-label={`Show featured title ${index+1}`} aria-current={index===heroIndex} onClick={()=>setHeroIndex(index)}/>)}</div>}
    </section>}
    {actionError && <InlineError message={actionError} onRetry={() => setActionError(null)} />}
    {home.error && <InlineError message={home.error} onRetry={() => void actions.homeRefresh()} />}
    {heroLoading && !showFullSkeleton ? <div className="home-loading-hero poster-loading-shimmer" role="status" aria-label="Loading featured titles"><span className="home-loading-hero-copy"><i className="poster-loading-shimmer"/><i className="poster-loading-shimmer"/><i className="poster-loading-shimmer"/></span></div> : null}
    {showFullSkeleton ? <HomeLoadingSkeleton showHero={heroEnabled && !hero} /> : null}

    {continueWatchingVisible && (continueWatchingLoading || cwRemoval.visible.length > 0) && <section className="home-cw-section" aria-busy={continueWatchingLoading}>
      <div className="home-cw-heading"><h2>Continue Watching</h2></div>
      <HorizontalRail label="Continue Watching" trackRef={cwRailRef} className={`home-cw-rail style-${preferences?.style.toLowerCase() ?? 'wide'}`}>
        {continueWatchingLoading ? Array.from({ length: 5 }, (_, index) => <PosterLoadingCard key={index} variant="poster" className="home-cw-skeleton" />) : cwRemoval.visible.map((item) => <ContinueCard wide={(preferences?.style.toLowerCase() ?? 'wide') === 'wide'} key={`${item.parentMetaId}:${item.videoId}`} item={item} disintegrating={cwRemoval.bursting.has(`${item.parentMetaId}:${item.videoId}`)} blurArtwork={preferences?.blurNextUp&&!!item.isNextUp&&preferences?.useEpisodeThumbnails&&!!item.episodeThumbnail} useEpisodeThumbnails={preferences?.useEpisodeThumbnails ?? true} isBusy={busyKey === item.videoId} onResume={() => selectContinueItem(item)} onManual={isCloudItem(item)?undefined:() => playManually(item)} onRemove={() => cwRemoval.remove(item, () => runAction(item.videoId, item.isNextUp?'home.continueWatching.dismissUpNext':'home.continueWatching.remove', { contentId: item.parentMetaId, seasonNumber: item.isNextUp?item.nextUpSeedSeasonNumber:item.seasonNumber, episodeNumber: item.isNextUp?item.nextUpSeedEpisodeNumber:item.episodeNumber }))} onDetails={isCloudItem(item)?undefined:()=>openTitle(item.parentMetaType,item.parentMetaId,{ name: item.title, logo: item.logo, background: item.background })} onMarkWatched={() => cwRemoval.remove(item, () => runAction(item.videoId, 'home.continueWatching.markWatched', { parentMetaId: item.parentMetaId, parentMetaType: item.parentMetaType, videoId: item.videoId, title: item.title, seasonNumber: item.seasonNumber, episodeNumber: item.episodeNumber, episodeTitle: item.episodeTitle, released: item.released }))} onReset={item.isNextUp?undefined:()=>isCloudItem(item)?playCloud(item, true):navigate(playbackRoute(item, 'beginning'))} />)}
      </HorizontalRail>
    </section>}
    {preferences?.isVisible && upcomingRemoval.visible.length > 0 && <section className="home-cw-section"><div className="home-cw-heading"><h2>Upcoming</h2></div>
      <HorizontalRail label="Upcoming" trackRef={upcomingRailRef} className={`home-cw-rail style-${preferences.style.toLowerCase()}`}>{upcomingRemoval.visible.map((item) => <ContinueCard wide={preferences.style.toLowerCase() === 'wide'} key={`${item.parentMetaId}:next:${item.videoId}`} item={item} disintegrating={upcomingRemoval.bursting.has(`${item.parentMetaId}:next:${item.videoId}`)} blurArtwork={preferences.blurNextUp} useEpisodeThumbnails={preferences.useEpisodeThumbnails} onResume={() => selectContinueItem(item)} onManual={() => playManually(item)} onDetails={()=>openTitle(item.parentMetaType,item.parentMetaId,{ name: item.title, logo: item.logo, background: item.background })} onMarkWatched={() => upcomingRemoval.remove(item, () => runAction(`watched:${item.parentMetaId}`, 'home.continueWatching.markWatched', { parentMetaId: item.parentMetaId, parentMetaType: item.parentMetaType, videoId: item.videoId, title: item.title, seasonNumber: item.seasonNumber, episodeNumber: item.episodeNumber, episodeTitle: item.episodeTitle, released: item.released }))} onDismiss={() => upcomingRemoval.remove(item, () => runAction(`dismiss:${item.parentMetaId}`, 'home.continueWatching.dismissUpNext', { contentId: item.parentMetaId, seasonNumber: item.nextUpSeedSeasonNumber, episodeNumber: item.nextUpSeedEpisodeNumber }))} />)}</HorizontalRail>
    </section>}
    <HomeCollections shelves={home.shelves} />
    {showHomeEmpty && <EmptyState title="Your home is ready for content" message="Install an addon from Settings to add catalogs and discover titles here." icon={<Compass size={22} />} />}
  </div></ContinueActionHost>;
}

/** How long the pointer rests on the banner before its trailer starts (Kotlin HERO_TRAILER_START_DELAY_MS). */
export const HERO_TRAILER_DELAY_MS = 800;

/** The featured title's trailer, played while the pointer is over the banner. Follows the preview trailer settings. */
function HeroTrailer({ host, type, id, blocked, onActiveChange }: { host: RefObject<HTMLElement | null>; type: string; id: string; blocked: boolean; onActiveChange: (active: boolean) => void }) {
  const appearance = useFeatureSnapshot<AppearanceSnapshot>('appearance');
  const dataSaverOn = useDataSaverEnabled();
  const visible = useTabActive();
  const [hovered, setHovered] = useState(false);
  const [playing, setPlaying] = useState(false);
  const card = appearance?.cardStyle;
  const wanted = hovered && visible && !blocked && !dataSaverOn && appearance?.trailerPlaybackMode === 'in_app' && !!card?.hoverPreviewTrailerEnabled;
  useEffect(() => {
    const element = host.current;
    if (!element) return;
    const enter = (event: PointerEvent) => { if (event.pointerType !== 'touch') setHovered(true); };
    const leave = () => setHovered(false);
    // A move also counts: after a slide change the pointer is already inside, so no enter arrives.
    element.addEventListener('pointerenter', enter);
    element.addEventListener('pointermove', enter);
    element.addEventListener('pointerleave', leave);
    return () => { element.removeEventListener('pointerenter', enter); element.removeEventListener('pointermove', enter); element.removeEventListener('pointerleave', leave); };
  }, [host]);
  useEffect(() => {
    if (!wanted) { setPlaying(false); return; }
    const timer = window.setTimeout(() => setPlaying(true), HERO_TRAILER_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [wanted]);
  const active = wanted && playing;
  useEffect(() => { onActiveChange(active); return () => onActiveChange(false); }, [active, onActiveChange]);
  if (!active) return null;
  return <div className="home-hero-trailer"><HoverTrailer ownerId={`hero:${type}:${id}`} type={type} id={id} soundEnabled={card.hoverPreviewTrailerSoundEnabled} startSeconds={card.hoverPreviewTrailerStartSeconds} onReady={() => {}} onDone={() => setPlaying(false)} /></div>;
}

// Resize only this small controller, not the retained Home content tree.
function HomeViewportMetrics({ host }: { host: RefObject<HTMLDivElement | null> }) {
  const active = useContext(HomeVisibility);
  const viewport = useViewportSize(active);
  useLayoutEffect(() => {
    if (!active || !host.current) return;
    applyHomeViewportMetrics(host.current, viewport.width, viewport.height);
  }, [active, host, viewport]);
  return null;
}

function applyHomeViewportMetrics(element: HTMLDivElement, width: number, height: number) {
  const unit = 1.08, widthDp = width / unit, heightDp = height / unit;
  const wideProgress = Math.max(0, Math.min(1, (widthDp / heightDp - 16 / 9) / (32 / 9 - 16 / 9)));
  const baseline = Math.max(460, Math.min(640, widthDp * .56));
  const gutter = (widthDp >= 1440 ? 32 : widthDp >= 1024 ? 28 : widthDp >= 768 ? 24 : 16) * unit;
  const values = {
    '--home-hero-height': `${(baseline + (Math.max(baseline, heightDp) - baseline) * wideProgress) * unit}px`,
    '--home-hero-inset': `${gutter + (120 * unit - gutter) * wideProgress}px`,
    '--home-hero-bottom': `${(40 + 152 * wideProgress) * unit}px`,
    '--page-gutter': `${gutter}px`,
  };
  for (const [property, value] of Object.entries(values)) {
    if (element.style.getPropertyValue(property) !== value) element.style.setProperty(property, value);
  }
}

/** Visibility changes only update lifecycle work, not the retained Home content. */
function HomeActivity({ viewKey, locationKey, resetScroll, heroIndexRef, heroIndex, heroKey, settledHero, heroActive, heroDragging, heroCount, setHeroIndex, onError }: {
  viewKey: string; locationKey: string; resetScroll: boolean; heroIndexRef: RefObject<number>;
  heroIndex: number; heroKey: string; settledHero: string | null; heroActive: boolean; heroDragging: boolean; heroCount: number;
  setHeroIndex: Dispatch<SetStateAction<number>>; onError: Dispatch<SetStateAction<string | null>>;
}) {
  const visible = useContext(HomeVisibility);
  useLayoutEffect(() => {
    if (!visible) return;
    const main = document.querySelector<HTMLElement>('.main-area');
    if (!main) return;
    if (resetScroll) consumedHomeScrollResets.add(locationKey);
    main.scrollTop = resetScroll ? 0 : homeViewPositions.get(viewKey)?.scrollTop ?? 0;
    const save = () => homeViewPositions.set(viewKey, { scrollTop: main.scrollTop, heroIndex: heroIndexRef.current });
    main.addEventListener('scroll', save, { passive: true });
    return () => { main.removeEventListener('scroll', save); };
  }, [visible, viewKey, resetScroll, locationKey, heroIndexRef]);
  useEffect(() => {
    if (!visible || !heroActive || heroDragging || heroCount < 2 || settledHero !== heroKey) return;
    if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
    const timer = setTimeout(() => { if (document.visibilityState === 'visible') setHeroIndex(index => (index + 1) % heroCount); }, 8000);
    return () => clearTimeout(timer);
  }, [visible, heroIndex, heroCount, heroActive, heroDragging, heroKey, settledHero, setHeroIndex]);
  return visible ? <><PartyButton /><FullscreenButton onError={onError} /></> : null;
}

function HomeLoadingSkeleton({ showHero }: { showHero: boolean }) {
  return <div className="home-loading-skeleton" role="status" aria-label="Loading titles">
    {showHero && <div className="home-loading-hero poster-loading-shimmer"><span className="home-loading-hero-copy"><i className="poster-loading-shimmer"/><i className="poster-loading-shimmer"/><i className="poster-loading-shimmer"/></span></div>}
    {[0, 1, 2].map((row) => <section className="home-loading-shelf" key={row}>
      <span className="home-loading-heading poster-loading-shimmer" />
      <div className="home-loading-posters">{Array.from({ length: 8 }, (_, index) => <PosterLoadingCard key={index} variant="card" />)}</div>
    </section>)}
  </div>;
}

/** Kotlin ContinueWatchingClickAction.opensDetails. */
export function continueClickOpensDetails(action: string | undefined, item: { isNextUp?: boolean; released?: string | null }, now = Date.now()): boolean {
  switch ((action ?? 'STREAM').toUpperCase()) {
    case 'DETAILS': return true;
    case 'DETAILS_FOR_UPCOMING': {
      if (!item.isNextUp || !item.released) return false;
      const release = new Date(item.released).getTime();
      return Number.isFinite(release) && release > now;
    }
    default: return false;
  }
}

// The custom poster address is applied for display only, so it is never saved with watch progress.
function useContinuePosters(item: ContinueItem, appearance: AppearanceSnapshot | null | undefined) {
  const pattern = appearance?.posters?.activeScreens?.includes('continue_watching') ? appearance.posters.pattern : '';
  const [custom, setCustom] = useState<{ poster?: string | null; background?: string | null }>({});
  useEffect(() => {
    setCustom({});
    if (!pattern) return;
    let active = true;
    const resolve = (shape: string) => call<{ url: string | null }>('posters.resolve', { id: item.parentMetaId, type: item.parentMetaType.toLowerCase() === 'movie' ? 'movie' : 'series', screen: 'continue_watching', shape });
    // A custom address that fails to load is dropped, so the original art stays.
    const show = (shape: string, field: 'poster' | 'background') => resolve(shape).then(({ url }) => {
      if (!active || !url) return;
      const image = new Image();
      image.onload = () => { if (active) setCustom((current) => ({ ...current, [field]: url })); };
      image.src = url;
    }).catch(() => {});
    void show('poster', 'poster');
    void show('landscape', 'background');
    return () => { active = false; };
  }, [pattern, item.parentMetaId, item.parentMetaType]);
  const poster = custom.poster || item.poster;
  return { poster, background: custom.background || item.background, imageUrl: item.imageUrl === item.poster ? poster : item.imageUrl };
}

function ContinueCard({ item, isBusy, disintegrating = false, onResume, onManual, onRemove, onReset, onDismiss, onDetails, onMarkWatched, blurArtwork = false, useEpisodeThumbnails = true, wide = false }: {
  item: ContinueItem; isBusy?: boolean; disintegrating?: boolean; blurArtwork?: boolean; useEpisodeThumbnails?: boolean; wide?: boolean; onResume: () => void; onManual?: () => void; onRemove?: () => void | Promise<void>; onReset?: () => void; onDismiss?: () => void | Promise<void>; onDetails?:()=>void; onMarkWatched?: () => void | Promise<void>;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const presentAction = useContinueActionHost();
  const artRef = useRef<HTMLButtonElement>(null);
  const [sourceRect, setSourceRect] = useState<SourceRect | null>(null);
  const sourceInstance = useId();
  const sourceKey = `cw:${item.parentMetaId}:${item.videoId}:${sourceInstance}`;
  const openActions = () => { setSourceRect(rectOf(artRef.current)); setMenuOpen(true); };
  const hold=useCardHold(openActions);
  const progress = Math.max(0, Math.min(100, item.progressPercent ?? item.progressFraction * 100));
  const remaining=Math.max(1,Math.ceil((item.durationMs-item.resumePositionMs)/60000));
  const badge=item.isNextUp?(item.isReleaseAlert?(item.isNewSeasonRelease?'New Season':'New Episode'):item.released&&new Date(item.released).getTime()>Date.now()?new Date(item.released).toLocaleDateString(undefined,{month:'short',day:'numeric'}):'Up Next'):item.durationMs>0?(remaining>=60?`${Math.floor(remaining/60)}h ${remaining%60}m left`:`${remaining}m left`):`${Math.max(1,Math.min(99,Math.round(progress)))}% watched`;
  const appearance = useFeatureSnapshot<AppearanceSnapshot>('appearance');
  const depthOn = depthActive(appearance?.cardDepth, 'continueWatching');
  const { poster, background, imageUrl } = useContinuePosters(item, appearance);
  const artwork = (useEpisodeThumbnails ? item.episodeThumbnail : null) || imageUrl || background || poster;
  const cardContent=<>
      {!item.isNextUp && <span className="home-cw-progress"><i style={{ width: `${progress}%` }} /></span>}
      <span className="home-cw-badge">{badge}</span>
      {item.shufflePlayback && <span className="home-cw-shuffle" role="img" aria-label="Shuffle" title="Shuffle"><Shuffle size={16} aria-hidden="true" /></span>}
      <span className="home-cw-art-copy">{item.seasonNumber!=null&&item.episodeNumber!=null&&<small>S{item.seasonNumber} E{item.episodeNumber}</small>}<strong>{item.title}</strong>{item.episodeTitle&&<small>{item.episodeTitle}</small>}</span>
  </>;
  // The wide card keeps the artwork in its own strip and lays the text out beside it (upstream ContinueWatchingWideCard).
  // The long-press dialog stays on the full-art layout above.
  const stripArtwork=(useEpisodeThumbnails?item.episodeThumbnail:null)||poster||background||imageUrl;
  const wideContent=<>
      <span className="home-cw-strip">{blurArtwork&&<span className="home-cw-blurred-image" style={{backgroundImage:stripArtwork?`url("${stripArtwork}")`:undefined}}/>}<span className="home-cw-strip-art" style={{backgroundImage:!blurArtwork&&stripArtwork?`url("${stripArtwork}")`:undefined}}/></span>
      {item.shufflePlayback && <span className="home-cw-shuffle" role="img" aria-label="Shuffle" title="Shuffle"><Shuffle size={16} aria-hidden="true" /></span>}
      <span className="home-cw-wide-copy">
        <span className="home-cw-wide-title"><strong>{item.title}</strong>{item.isNextUp&&<span className="home-cw-badge">{badge}</span>}</span>
        <small>{item.seasonNumber!=null&&item.episodeNumber!=null?`S${item.seasonNumber} E${item.episodeNumber}`:'Movie'}</small>
        {item.episodeTitle&&<small>{item.episodeTitle}</small>}
        {!item.isNextUp && <span className="home-cw-wide-foot">{progress>0&&<span className="home-cw-progress"><i style={{ width: `${progress}%` }} /></span>}<small className="home-cw-badge">{badge}</small></span>}
      </span>
  </>;
  return <article className={`home-cw-card ${menuOpen?'action-anchor-hidden':''} ${blurArtwork ? "blur-artwork" : ""} ${depthOn?'has-card-depth':''} ${disintegrating?'is-disintegrating':''}`} style={depthOn ? depthVars(appearance?.cardDepth) : undefined} data-flip-key={`${item.parentMetaId}:${item.videoId}`}>
    {disintegrating && !menuOpen && <span className="disintegration-burst" aria-hidden="true"><i/><i/><i/><i/><i/><i/><i/><i/><i/><i/></span>}
    <button {...hold} data-source-key={sourceKey} ref={artRef} className={`home-cw-art ${depthOn?'depth-frame':''}`} onClick={onResume} onContextMenu={event=>{event.preventDefault();openActions();}} aria-label={`Resume ${item.title}`} style={{ backgroundImage: artwork && !wide ? `linear-gradient(0deg,rgba(0,0,0,.82),transparent 60%),url("${artwork}")` : undefined }}>
      {wide?wideContent:<>{blurArtwork&&<span className="home-cw-blurred-image" style={{backgroundImage:artwork?`url("${artwork}")`:undefined}}/>}{cardContent}</>}
    </button>
    <div className="home-cw-copy"><div className="home-cw-text"><strong title={item.title}>{item.title}</strong><span>{item.subtitle || (item.isNextUp ? 'Next episode' : item.providerName || 'Continue watching')}</span></div>
      <button className="home-icon-button" aria-label="More continue watching actions" aria-expanded={menuOpen} onClick={openActions}><MoreHorizontal size={18} /></button>
    </div>
    {menuOpen && <ContinueActionPortal><HomeActionDialog title={item.title} poster={poster} artwork={<div className="home-cw-art home-cw-zoom" style={{backgroundImage:artwork?`linear-gradient(0deg,rgba(0,0,0,.82),transparent 60%),url("${artwork}")`:undefined}}>{cardContent}</div>} subtitle={item.subtitle} sourceKey={sourceKey} sourceRect={sourceRect} onClose={()=>{setMenuOpen(false);presentAction?.(null);}} onDestructiveAction={onRemove ?? onDismiss}>{onDetails&&<button onClick={()=>{setMenuOpen(false);presentAction?.(null);onDetails();}}>Go to details <Info size={18}/></button>}{onManual&&<button onClick={()=>{setMenuOpen(false);presentAction?.(null);onManual();}}>Play manually <Play size={18} fill="currentColor"/></button>}{onReset && <button disabled={isBusy} onClick={()=>{setMenuOpen(false);presentAction?.(null);onReset();}}>Start from beginning <RotateCcw size={18} /></button>}{onMarkWatched && item.canMarkWatched && <button disabled={isBusy} onClick={()=>{setMenuOpen(false);presentAction?.(null);onMarkWatched();}}>Mark as watched <CheckCircle2 size={18} /></button>}{onRemove && <button disabled={isBusy} className="destructive" onClick={()=>{setMenuOpen(false);onRemove();}}>Remove <Trash2 size={18} /></button>}{onDismiss && <button disabled={isBusy} className="destructive" onClick={()=>{setMenuOpen(false);onDismiss();}}>Remove <Trash2 size={18} /></button>}</HomeActionDialog></ContinueActionPortal>}
  </article>;
}

