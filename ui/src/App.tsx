import * as React from 'react';
import { useState, useEffect, useCallback, useRef } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Checkbox } from '@/components/ui/checkbox';
import { Separator } from '@/components/ui/separator';
import { Toaster } from '@/components/ui/sonner';
import { Badge } from '@/components/ui/badge';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent,
  AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { ScrollArea } from '@/components/ui/scroll-area';
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { toast } from 'sonner';
import {
  Sidebar, SidebarProvider, SidebarTrigger, SidebarContent, SidebarFooter,
  SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader,
  SidebarMenu, SidebarMenuAction, SidebarMenuBadge, SidebarMenuButton, SidebarMenuItem,
} from '@/components/ui/sidebar';
import { Tooltip, TooltipTrigger, TooltipContent, TooltipProvider } from '@/components/ui/tooltip';
import { Skeleton } from '@/components/ui/skeleton';
import { ContentBody } from '@/components/ContentBody';
import {
  Search, Plus, Sun, Moon, X, ExternalLink, Cloud,
  Star, FolderPlus, Folder, FolderOpen, Inbox, BookOpen, Pencil, Trash2, Link2, ChevronLeft, ChevronRight,
} from 'lucide-react';

interface Entry {
  id: string;
  title: string;
  source_url: string;
  source_type: string;
  created_at: string;
  snippet: string;
  tags?: string[];
  starred: boolean;
  author?: string;
  derived_from?: string[];
  confidence?: number;
}

interface Connection {
  from: string;
  to: string;
  kind: string;
  author: string;
  note: string;
  confidence: number;
}

/**
 * An icon-only control. shadcn's Tooltip replaces the native `title` — but a
 * tooltip is NOT an accessible name (Radix sets none), so the label is also
 * cloned onto the child as `aria-label`. Without this every icon-only control
 * in the app is anonymous to a screen reader.
 */
function Tip({ label, children }: { label: string; children: React.ReactElement<{ 'aria-label'?: string }> }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {React.cloneElement(children, { 'aria-label': label })}
      </TooltipTrigger>
      <TooltipContent side="bottom">{label}</TooltipContent>
    </Tooltip>
  );
}

interface Stats { total_entries: number; }

const API = '';
const PER_PAGE = 24;
const SOURCE_TYPES = ['all', 'web', 'x', 'youtube', 'github', 'reddit', 'note', 'starred'] as const;
type SourceFilter = (typeof SOURCE_TYPES)[number];
type Theme = 'dark' | 'light';

const SRC_LABELS: Record<string, string> = { x: 'X', youtube: 'YT', github: 'GH', reddit: 'Reddit', web: 'Web', feed: 'Feed', note: 'Note' };

/** The typed connection vocabulary. One list, so the menu and the labels agree. */
const CONNECTION_KINDS: { value: string; label: string }[] = [
  { value: 'references', label: 'references' },
  { value: 'supports', label: 'supports' },
  { value: 'contradicts', label: 'contradicts' },
  { value: 'derived_from', label: 'derived from' },
];

function timeAgo(iso: string) {
  const diff = Date.now() - new Date(iso).getTime();
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return 'now';
  if (mins < 60) return `${mins}m`;
  const h = Math.floor(mins / 60);
  if (h < 24) return `${h}h`;
  return `${Math.floor(h / 24)}d`;
}

/**
 * Make a card snippet safe to inject as HTML. The FTS5 snippet carries <mark>
 * highlight tags we want to keep, but list snippets are otherwise raw stored
 * content — so escape everything first, then restore ONLY the mark tags. Any
 * stored <script>/<img onerror> therefore renders as inert text.
 */
function safeSnippet(snippet: string): string {
  return snippet
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/&lt;mark&gt;/g, '<mark>')
    .replace(/&lt;\/mark&gt;/g, '</mark>');
}

/**
 * Reduce raw stored content (HTML or Markdown) to readable plain text for a
 * card snippet, keeping the FTS <mark> highlights intact. Without this a GitHub
 * README card shows the literal source: `<p align="center"> <img src=...` and
 * `ripgrep (rg) -----------`.
 */
function toPlainText(s: string): string {
  return s
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<\/?(?!mark\b)[a-zA-Z][^>]*>/g, ' ')
    // A snippet is cut at 200 chars, so it can END mid-tag with no closing '>'.
    .replace(/<[^>]*$/, ' ')
    .replace(/^\s{0,3}#{1,6}\s+/gm, '')
    .replace(/^\s{0,3}[-*+]\s+/gm, '')
    .replace(/^\s{0,3}\d+\.\s+/gm, '')
    .replace(/^\s{0,3}[-=]{2,}\s*$/gm, ' ')
    .replace(/[*_~`|>]+/g, ' ')
    .replace(/&(?:[a-z]+|#\d+);/gi, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Strip the scheme from a URL so a source link reads compactly. */
function prettyUrl(url: string): string {
  return url.replace(/^https?:\/\//, '').replace(/\/$/, '');
}

export default function App() {
  const [entries, setEntries] = useState<Entry[]>([]);
  // Size of the CURRENT view (whole library, a collection, or Starred).
  const [total, setTotal] = useState<number | null>(null);
  const [stats, setStats] = useState<Stats | null>(null);
  const [query, setQuery] = useState('');
  const [loading, setLoading] = useState(true);
  const [page, setPage] = useState(1);
  const [detail, setDetail] = useState<Entry | null>(null);
  const [detailContent, setDetailContent] = useState<string | null>(null);
  const [related, setRelated] = useState<Entry[] | null>(null);
  const [connections, setConnections] = useState<Connection[]>([]);
  const [colOpen, setColOpen] = useState(false);
  const [colFor, setColFor] = useState<string | null>(null);
  const [colName, setColName] = useState('');
  const [collections, setCollections] = useState<{ id: string; name: string; count: number }[]>([]);
  const [editing, setEditing] = useState(false);
  const [editTitle, setEditTitle] = useState('');
  const [editContent, setEditContent] = useState('');
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>('all');
  const [captureOpen, setCaptureOpen] = useState(false);
  const [captureUrl, setCaptureUrl] = useState('');
  const [capturing, setCapturing] = useState(false);
  const [month, setMonth] = useState<string | null>(null);
  const [noteOpen, setNoteOpen] = useState(false);
  const [noteText, setNoteText] = useState('');
  const [noteTitle, setNoteTitle] = useState('');
  const [savingNote, setSavingNote] = useState(false);
  const [syncOpen, setSyncOpen] = useState(false);
  const [syncConfigured, setSyncConfigured] = useState(false);
  const [syncEmail, setSyncEmail] = useState('');
  const [syncServerUrl, setSyncServerUrl] = useState('');
  const [syncPassword, setSyncPassword] = useState('');
  const [syncing, setSyncing] = useState(false);
  // Index of the roving selection in the result list (↑/↓ + Enter).
  const [selected, setSelected] = useState(0);
  // null = all entries, 'starred' = the built-in collection, else a collection id.
  const [collectionFilter, setCollectionFilter] = useState<string | null>(null);
  const [newCol, setNewCol] = useState('');
  // Collection ids the currently-open entry belongs to.
  const [colMembers, setColMembers] = useState<string[]>([]);
  // Rail width, dragged on its right edge and remembered between visits.
  const [railWidth, setRailWidth] = useState<number>(() => {
    const saved = Number(localStorage.getItem('pliny.railWidth'));
    return saved >= 168 && saved <= 360 ? saved : 204;
  });
  // Pending destructive action. Entries and collections share one confirmation:
  // deleting a collection used to fire instantly from an always-visible action.
  const [pendingDelete, setPendingDelete] = useState<
    { kind: 'entry' | 'collection'; id: string; label: string; note?: string } | null
  >(null);
  // The row being dragged, and the rail item it is hovering over.
  const [dragEntry, setDragEntry] = useState<Entry | null>(null);
  const [dragOver, setDragOver] = useState<string | null>(null);
  const [theme, setTheme] = useState<Theme>(() => {
    if (typeof window === 'undefined') return 'dark';
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  });
  const searchRef = useRef<HTMLInputElement>(null);
  const debounceRef = useRef<ReturnType<typeof setTimeout>>(undefined);

  // Theme: apply + listen to system changes
  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    localStorage.setItem('pliny-theme', theme);
  }, [theme]);

  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const handler = (e: MediaQueryListEvent) => {
      if (!localStorage.getItem('pliny-theme')) setTheme(e.matches ? 'light' : 'dark');
    };
    mq.addEventListener('change', handler);
    return () => mq.removeEventListener('change', handler);
  }, []);

  const showToast = (msg: string) => toast(msg);

  /** Delete an entry and refresh whatever shows it. */
  const deleteEntry = async (id: string) => {
    setPendingDelete(null);
    try {
      await fetch(`${API}/api/entry/${id}`, { method: 'DELETE' });
      setDetail(null); setDetailContent(null); setRelated(null); setConnections([]);
      fetchEntries(query, page); fetchStats();
      showToast('Deleted');
    } catch { showToast('Error'); }
  };

  const fetchEntries = useCallback(async (q = '', pg = 1) => {
    setLoading(true);
    try {
      const p = new URLSearchParams({ q, limit: String(PER_PAGE), page: String(pg) });
      if (month) {
        p.set('from', `${month}-01`);
        const [y, m] = month.split('-').map(Number);
        p.set('to', `${month}-${String(new Date(y, m, 0).getDate()).padStart(2, '0')}`);
      }
      if (collectionFilter === 'starred') p.set('starred', 'true');
      else if (collectionFilter) p.set('collection', collectionFilter);
      const r = await fetch(`${API}/api/entries?${p}`);
      const d = await r.json();
      setEntries(d.entries || []);
      setTotal(typeof d.total === 'number' ? d.total : null);
    } catch { /* */ }
    finally { setLoading(false); }
    // `month` and `collectionFilter` are read above: listing them here is what
    // makes the month filter actually apply (it silently did nothing before).
  }, [month, collectionFilter]);

  const fetchCollections = useCallback(async () => {
    try {
      const r = await fetch(`${API}/api/collections`);
      if (r.ok) setCollections((await r.json()).collections || []);
    } catch { /* */ }
  }, []);

  const fetchStats = useCallback(async () => {
    try { const r = await fetch(`${API}/api/stats`); setStats(await r.json()); } catch { /* */ }
  }, []);

  useEffect(() => { fetchEntries(); fetchStats(); }, [fetchEntries, fetchStats, month]);
  useEffect(() => { fetchCollections(); }, [fetchCollections]);
  useEffect(() => { localStorage.setItem('pliny.railWidth', String(railWidth)); }, [railWidth]);

  const fmtMonth = (ym: string) => new Date(+ym.split('-')[0], +ym.split('-')[1] - 1)
    .toLocaleString('default', { month: 'long', year: 'numeric' });
  const shiftMonth = (dir: number) => {
    if (!month) return;
    const [y, m] = month.split('-').map(Number);
    const d = new Date(y, m - 1 + dir, 1);
    setMonth(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`);
  };

  // Debounced live search
  const onQueryChange = (value: string) => {
    setQuery(value);
    clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => {
      setPage(1);
      fetchEntries(value, 1);
    }, 300);
  };

  const doSearch = (e: React.FormEvent) => {
    e.preventDefault();
    clearTimeout(debounceRef.current);
    setPage(1);
    fetchEntries(query, 1);
  };

  /** Open the collection membership picker for an entry. */
  const openCollections = async (entryId: string) => {
    setColFor(entryId);
    setColName('');
    try {
      const [cr, mr] = await Promise.all([
        fetch(`${API}/api/collections`),
        fetch(`${API}/api/entry/${entryId}/collections`),
      ]);
      if (cr.ok) setCollections((await cr.json()).collections || []);
      if (mr.ok) setColMembers((await mr.json()).collections || []);
    } catch { /* */ }
    setColOpen(true);
  };

  /** Add or remove an entry from a collection. */
  const toggleMembership = async (collectionId: string, entryId: string, isMember: boolean) => {
    try {
      const r = await fetch(
        `${API}/api/collection/${collectionId}/${isMember ? 'remove' : 'add'}`,
        { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ entry_id: entryId }) },
      );
      if (r.ok) {
        setColMembers(prev => isMember ? prev.filter(x => x !== collectionId) : [...prev, collectionId]);
        fetchCollections();
        if (collectionFilter === collectionId) fetchEntries(query, page);
      }
    } catch { /* */ }
  };

  /** Create a collection from the rail and switch to it. */
  const createCollection = async (e: React.FormEvent) => {
    e.preventDefault();
    const name = newCol.trim();
    if (!name) return;
    try {
      const r = await fetch(`${API}/api/collections`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name }),
      });
      if (r.ok) {
        const created = await r.json();
        setNewCol('');
        await fetchCollections();
        setCollectionFilter(created.id);
        setPage(1);
      }
    } catch { /* */ }
  };

  /** Drag the rail's right edge, clamped so no label disappears. */
  const startRailResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startWidth = railWidth;
    const move = (ev: MouseEvent) =>
      setRailWidth(Math.min(360, Math.max(168, startWidth + ev.clientX - startX)));
    const stop = () => {
      document.removeEventListener('mousemove', move);
      document.removeEventListener('mouseup', stop);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
    };
    document.addEventListener('mousemove', move);
    document.addEventListener('mouseup', stop);
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
  };

  /** File a dragged entry into a collection — or star it — from the rail. */
  const fileInto = async (target: string, entry: Entry) => {
    try {
      if (target === 'starred') {
        // The endpoint TOGGLES, so a drop must never un-star an existing
        // favourite: check the row's own state first and no-op when it is set.
        if (entry.starred) { showToast('Already in Starred'); return; }
        const r = await fetch(`${API}/api/entry/${entry.id}/star`, { method: 'POST' });
        if (!r.ok) { showToast('Error'); return; }
        setEntries(prev => prev.map(e => (e.id === entry.id ? { ...e, starred: true } : e)));
        showToast('Starred');
      } else {
        const r = await fetch(`${API}/api/collection/${target}/add`, {
          method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ entry_id: entry.id }),
        });
        if (!r.ok) { showToast('Error'); return; }
        showToast(`Added to ${collections.find(c => c.id === target)?.name ?? 'collection'}`);
      }
      await fetchCollections();
      if (collectionFilter === target) fetchEntries(query, page);
    } catch { showToast('Error'); }
  };

  /** Drop-target wiring for one rail item. */
  const dropProps = (target: string) => ({
    onDragOver: (e: React.DragEvent) => {
      // Gate on the TRANSFER, not on React state: `dragEntry` only exists after
      // a re-render, and a drop that arrives before one would be refused.
      if (!e.dataTransfer.types.includes('text/plain')) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = 'copy';
      if (dragOver !== target) setDragOver(target);
    },
    onDragLeave: () => setDragOver(d => (d === target ? null : d)),
    onDrop: (e: React.DragEvent) => {
      e.preventDefault();
      // The id travels with the drag, so the drop does not depend on a render
      // having happened since dragstart (state would be stale on a fast drop).
      const id = e.dataTransfer.getData('text/plain');
      const entry = (id ? entries.find(x => x.id === id) : undefined) ?? dragEntry;
      if (entry) fileInto(target, entry);
      setDragOver(null);
      setDragEntry(null);
    },
  });

  /** Delete a user collection (the built-in Starred is not in this table). */
  const deleteCollection = async (id: string) => {
    setPendingDelete(null);
    try {
      const r = await fetch(`${API}/api/collection/${id}`, { method: 'DELETE' });
      if (r.ok) {
        if (collectionFilter === id) setCollectionFilter(null);
        await fetchCollections();
      }
    } catch { /* */ }
  };

  /** Add an entry to a named collection, creating that collection if it is new. */
  const addToCollection = async (entryId: string, rawName: string) => {
    const name = rawName.trim();
    if (!name) return;
    try {
      // INSERT OR IGNORE on the server, so re-using a name returns its id.
      const cr = await fetch(`${API}/api/collections`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name }),
      });
      if (!cr.ok) { showToast('Error'); return; }
      const col = await cr.json();
      const ar = await fetch(`${API}/api/collection/${col.id}/add`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ entry_id: entryId }),
      });
      if (ar.ok) {
        setColName('');
        setColMembers(prev => prev.includes(col.id) ? prev : [...prev, col.id]);
        await fetchCollections();
        showToast(`Added to ${col.name}`);
      } else showToast('Error');
    } catch { showToast('Error'); }
  };

  const doToggleStar = async (id: string) => {
    try {
      const r = await fetch(`${API}/api/entry/${id}/star`, { method: 'POST' });
      if (r.ok) {
        const d = await r.json();
        setEntries(prev => prev.map(e => e.id === id ? { ...e, starred: d.starred } : e));
        if (detail?.id === id) setDetail(prev => prev ? { ...prev, starred: d.starred } : null);
      }
    } catch { /* */ }
  };

  const doCapture = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!captureUrl.trim()) return;
    setCapturing(true);
    try {
      const r = await fetch(`${API}/api/ingest/add-url`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url: captureUrl.trim() }),
      });
      const d = await r.json();
      if (d.status === 'ingested') {
        setCaptureUrl(''); setCaptureOpen(false);
        fetchEntries(query, page); fetchStats();
        showToast('Saved');
      } else if (d.status === 'duplicate') {
        setCaptureUrl(''); setCaptureOpen(false);
        showToast('Already saved');
      } else { showToast('No content found'); }
    } catch { showToast('Error'); }
    finally { setCapturing(false); }
  };

  const doSaveNote = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!noteText.trim()) return;
    setSavingNote(true);
    try {
      const r = await fetch(`${API}/api/notes`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          content: noteText.trim(),
          title: noteTitle.trim() || undefined,
        }),
      });
      const d = await r.json();
      if (d.status === 'created') {
        setNoteText(''); setNoteTitle(''); setNoteOpen(false);
        fetchEntries(query, page); fetchStats();
        showToast('Note saved');
      }
    } catch { showToast('Error'); }
    finally { setSavingNote(false); }
  };

  const openSync = async () => {
    setSyncOpen(true);
    try {
      const r = await fetch(`${API}/api/sync/status`);
      if (r.ok) {
        const d = await r.json();
        setSyncConfigured(!!d.configured);
      }
    } catch { /* */ }
  };

  const doSyncAccount = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!syncEmail.trim() || !syncPassword.trim()) return;
    setSyncing(true);
    try {
      const r = await fetch(`${API}/api/sync/account`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ email: syncEmail.trim(), server_url: syncServerUrl.trim(), password: syncPassword }),
      });
      if (r.ok) { setSyncConfigured(true); setSyncPassword(''); showToast('Sync account connected'); }
      else showToast('Sync account failed');
    } catch { showToast('Error'); }
    finally { setSyncing(false); }
  };

  const doSync = async (action: 'backup' | 'restore') => {
    if (!syncPassword.trim()) { showToast('Enter your password'); return; }
    setSyncing(true);
    try {
      const r = await fetch(`${API}/api/sync/${action}`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ password: syncPassword }),
      });
      if (r.ok) { showToast(action === 'backup' ? 'Backed up' : 'Restored'); setSyncPassword(''); fetchEntries(query, page); fetchStats(); }
      else showToast(`${action} failed`);
    } catch { showToast('Error'); }
    finally { setSyncing(false); }
  };

  const openDetail = async (entry: Entry) => {
    setDetail(entry); setDetailContent(null); setRelated(null); setConnections([]);
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}`);
      if (r.ok) {
        const d = await r.json();
        setDetailContent(d.content && d.content.length > 0 ? d.content : entry.snippet);
        // Adopt the fetched entry's own fields. A related-entry stub carries no
        // source_url/source_type, so without this its source link is dead and its
        // body renders in the wrong format.
        setDetail(prev => prev ? {
          ...prev,
          title: d.title ?? prev.title,
          source_url: d.source_url ?? prev.source_url,
          source_type: d.source_type ?? prev.source_type,
          author: d.author ?? prev.author,
          confidence: d.confidence ?? prev.confidence,
          derived_from: d.derived_from ?? prev.derived_from,
        } : prev);
      } else {
        setDetailContent(entry.snippet);
      }
    } catch { setDetailContent(entry.snippet); }
    // Fetch connections
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}/connections`);
      if (r.ok) {
        const d = await r.json();
        if (d.connections) setConnections(d.connections);
      }
    } catch { /* */ }
    // Fetch related entries
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}/related`);
      if (r.ok) {
        const d = await r.json();
        if (d.related && d.related.length > 0) {
          // Fetch titles for related IDs
          const relatedEntries: Entry[] = [];
          for (const rid of d.related.slice(0, 5)) {
            try {
              const rr = await fetch(`${API}/api/entry/${rid}`);
              if (rr.ok) {
                const rd = await rr.json();
                relatedEntries.push({ id: rid, title: rd.title || rid, source_url: rd.source_url || '', source_type: rd.source_type || 'web', created_at: rd.created_at || '', snippet: '', starred: false });
              }
            } catch { /* skip */ }
          }
          setRelated(relatedEntries);
        }
      }
    } catch { /* */ }
  };

  // 'starred' is a FLAG, not a source type. Filtering it by source_type matched
  // nothing, which left this chip dead until it filtered on the flag.
  const filtered = sourceFilter === 'all'
    ? entries
    : sourceFilter === 'starred'
      ? entries.filter(e => e.starred)
      : entries.filter(e => e.source_type === sourceFilter);

  // The sidebar only earns its column when it has something to show — an empty
  // 280px strip next to the prose is the worst of both widths.
  const hasSidebar = !!detail && ((detail.derived_from?.length ?? 0) > 0 || connections.length > 0 || (related?.length ?? 0) > 0);

  // Keyboard shortcuts
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { setDetail(null); setDetailContent(null); setCaptureOpen(false); setNoteOpen(false); }
      if ((e.metaKey || e.ctrlKey) && e.key === 'k') { e.preventDefault(); searchRef.current?.focus(); }
      if (e.key === '/' && document.activeElement !== searchRef.current) {
        e.preventDefault(); searchRef.current?.focus(); searchRef.current?.select();
      }
    };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
  }, []);

  // Reset the roving selection whenever the result set changes.
  useEffect(() => { setSelected(0); }, [query, sourceFilter, month, page]);

  // Roving selection: ↑/↓ move it, Enter opens. Ignored while typing in a field.
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA') return;
      if (detail || filtered.length === 0) return;
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const next = e.key === 'ArrowDown'
          ? Math.min(filtered.length - 1, selected + 1)
          : Math.max(0, selected - 1);
        setSelected(next);
        requestAnimationFrame(() => {
          document.querySelector(`[data-row="${next}"]`)?.scrollIntoView({ block: 'nearest' });
        });
      } else if (e.key === 'Enter') {
        e.preventDefault();
        const entry = filtered[selected];
        if (entry) openDetail(entry);
      }
    };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
  }, [filtered, selected, detail]);

  const activeCollectionName = collectionFilter === null
    ? 'All entries'
    : collectionFilter === 'starred'
      ? 'Starred'
      : (collections.find(c => c.id === collectionFilter)?.name ?? 'Collection');

  return (
    <TooltipProvider delayDuration={300}>
      <SidebarProvider
        style={{ '--sidebar-width': `${railWidth}px` } as React.CSSProperties}
        className="flex min-h-screen"
      >
      {/* Collections rail. shadcn Sidebar: it renders its own Sheet on mobile,
          which is what makes collections reachable on a narrow window. */}
      <Sidebar collapsible="offcanvas" className="border-r border-sidebar-border">
        <SidebarHeader className="px-3 pt-4 pb-1">
          <div className="flex items-baseline gap-2 px-1">
            <span className="font-mono text-[13px] font-medium tracking-tight text-foreground">pliny</span>
            {stats != null && (
              <span className="text-[11px] text-muted-foreground tabular-nums">{stats.total_entries}</span>
            )}
          </div>
        </SidebarHeader>

        <SidebarContent>
          <SidebarGroup className="py-0">
            <SidebarGroupContent>
              <SidebarMenu>
                <SidebarMenuItem>
                  <SidebarMenuButton
                    isActive={collectionFilter === null}
                    onClick={() => { setCollectionFilter(null); setPage(1); }}
                    className="text-[13px]"
                  >
                    <Inbox className="h-3.5 w-3.5" />
                    <span>All entries</span>
                  </SidebarMenuButton>
                </SidebarMenuItem>
                <SidebarMenuItem>
                  <SidebarMenuButton
                    isActive={collectionFilter === 'starred'}
                    onClick={() => { setCollectionFilter('starred'); setPage(1); }}
                    {...dropProps('starred')}
                    className={`text-[13px] ${dragOver === 'starred' ? 'ring-1 ring-inset ring-primary/70' : ''}`}
                  >
                    <Star className="h-3.5 w-3.5" />
                    <span>Starred</span>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>

          <SidebarGroup>
            <SidebarGroupLabel>Collections</SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {collections.map(c => (
                  <SidebarMenuItem key={c.id}>
                    <SidebarMenuButton
                      isActive={collectionFilter === c.id}
                      onClick={() => { setCollectionFilter(c.id); setPage(1); }}
                      {...dropProps(c.id)}
                      className={`text-[13px] ${dragOver === c.id ? 'ring-1 ring-inset ring-primary/70' : ''}`}
                    >
                      <Folder className="h-3.5 w-3.5" />
                      <span>{c.name}</span>
                    </SidebarMenuButton>
                    <SidebarMenuBadge className="text-[10px] tabular-nums text-muted-foreground">{c.count}</SidebarMenuBadge>
                    <SidebarMenuAction
                      onClick={() => setPendingDelete({ kind: 'collection', id: c.id, label: c.name, note: `Its ${c.count} ${c.count === 1 ? 'entry' : 'entries'} stay in your library.` })}
                      title="Delete collection"
                      aria-label={`Delete collection ${c.name}`}
                      className="text-muted-foreground/70 hover:text-red-400"
                    >
                      <X className="h-3 w-3" />
                    </SidebarMenuAction>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
              {collections.length === 0 && (
                <p className="px-2 py-1 text-[11px] text-muted-foreground leading-relaxed">
                  No collections yet. Starred is built in — add your own below.
                </p>
              )}
            </SidebarGroupContent>
          </SidebarGroup>
        </SidebarContent>

        <SidebarFooter className="px-3 pb-4">
          <form onSubmit={createCollection} className="flex items-center gap-1">
            <Input
              value={newCol}
              onChange={e => setNewCol(e.target.value)}
              placeholder="New collection"
              className="h-7 text-[12px]"
            />
            <Tip label="Create collection">
              <Button type="submit" size="icon" className="h-7 w-7 shrink-0" disabled={!newCol.trim()}>
                <Plus className="h-3.5 w-3.5" />
              </Button>
            </Tip>
          </form>
        </SidebarFooter>
      </Sidebar>

      {/* Drag to resize; double-click restores the default. */}
      <div
        onMouseDown={startRailResize}
        onDoubleClick={() => setRailWidth(204)}
        title="Drag to resize — double-click to reset"
        className="hidden md:block sticky top-0 h-screen w-1 shrink-0 cursor-col-resize transition-colors hover:bg-primary/40"
      />

      <main className="flex-1 min-w-0">
      <div className="max-w-[760px] mx-auto px-6 py-5 pb-24">
      {/* Header */}
      <header className="flex items-center justify-between h-11 mb-6">
        <div className="flex items-center gap-2 min-w-0">
          <SidebarTrigger className="-ml-1.5 md:hidden" />
          <div className="flex items-baseline gap-2.5 min-w-0">
          <h1 className="font-mono text-[13px] font-medium tracking-tight text-foreground md:hidden">pliny</h1>
          <span className="text-[13px] font-medium text-foreground truncate">{activeCollectionName}</span>
          {total != null && (
            <span className="text-[11px] text-muted-foreground tabular-nums">
              {total} {total === 1 ? 'entry' : 'entries'}
            </span>
            )}
          </div>
        </div>
        <div className="flex gap-2">
          <Button size="sm" className="h-7 px-2.5 text-xs gap-1.5" onClick={() => { setCaptureOpen(!captureOpen); setNoteOpen(false); }}>
            {captureOpen ? <X className="h-3.5 w-3.5" /> : <Plus className="h-3.5 w-3.5" />}
            Capture
          </Button>
          <Button variant="ghost" size="sm" className="h-7 px-2.5 text-xs" onClick={() => { setNoteOpen(!noteOpen); setCaptureOpen(false); }}>
            Note
          </Button>
          <Separator orientation="vertical" className="h-4 mx-1" />
          <Tip label="Backup & sync">
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={openSync}>
              <Cloud className="h-4 w-4" />
            </Button>
          </Tip>
          <Tip label={`Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`}>
            <Button
              variant="ghost" size="icon" className="h-7 w-7"
              onClick={() => {
                localStorage.removeItem('pliny-theme');
                setTheme(t => t === 'dark' ? 'light' : 'dark');
              }}
            >
              {theme === 'dark' ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
            </Button>
          </Tip>
        </div>
      </header>

      {/* Capture form */}
      {captureOpen && (
        <form onSubmit={doCapture} className="flex gap-2 mb-4 animate-fade-in">
          <Input
            type="url" value={captureUrl} onChange={e => setCaptureUrl(e.target.value)}
            placeholder="Paste a URL to capture..." autoFocus
          />
          <Button type="submit" disabled={capturing || !captureUrl.trim()} size="sm">
            {capturing ? 'Saving...' : 'Save'}
          </Button>
        </form>
      )}

      {/* Note form */}
      {noteOpen && (
        <form onSubmit={doSaveNote} className="flex flex-col gap-2 mb-4 animate-fade-in">
          <Input
            type="text"
            value={noteTitle}
            onChange={e => setNoteTitle(e.target.value)}
            placeholder="Title (optional)"
            autoFocus
          />
          <textarea
            value={noteText}
            onChange={e => setNoteText(e.target.value)}
            placeholder="Write your note..."
            className="flex min-h-[120px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 resize-y"
          />
          <Button type="submit" disabled={savingNote || !noteText.trim()} size="sm" className="self-end">
            {savingNote ? 'Saving...' : 'Save Note'}
          </Button>
        </form>
      )}

      {/* Toolbar: search + month */}
      <div className="flex items-center gap-3 mb-3">
        <form onSubmit={doSearch} className="relative flex-1">
          <Search className="absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground pointer-events-none" />
          <Input
            ref={searchRef}
            type="text"
            value={query}
            onChange={e => onQueryChange(e.target.value)}
            placeholder="Search your knowledge"
            className="pl-8 h-8 text-[13px]"
            autoFocus
          />
          <kbd className="absolute right-2.5 top-1/2 -translate-y-1/2 text-[10px] text-muted-foreground pointer-events-none hidden sm:inline font-mono">
            /
          </kbd>
        </form>
        {month ? (
          <div className="flex items-center shrink-0">
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => shiftMonth(-1)}><ChevronLeft className="h-3.5 w-3.5" /></Button>
            <span className="text-[12px] text-muted-foreground tabular-nums min-w-[104px] text-center">{fmtMonth(month)}</span>
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => shiftMonth(1)}><ChevronRight className="h-3.5 w-3.5" /></Button>
            <Button variant="ghost" size="sm" className="h-7 px-2 text-[11px] text-muted-foreground" onClick={() => setMonth(null)}>All time</Button>
          </div>
        ) : (
          <Button variant="ghost" size="sm" className="h-7 px-2 text-[12px] text-muted-foreground gap-1 shrink-0"
            onClick={() => {
              const now = new Date();
              setMonth(`${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`);
            }}>
            Browse by month <ChevronRight className="h-3 w-3" />
          </Button>
        )}
      </div>

      {/* Filters: one mutually-exclusive group, so it is a ToggleGroup */}
      <ToggleGroup
        type="single"
        value={sourceFilter}
        onValueChange={(v: string) => { if (v) { setSourceFilter(v as typeof sourceFilter); setPage(1); } }}
        className="justify-start gap-1 mb-4 flex-wrap"
      >
        {SOURCE_TYPES.map(t => (
          <ToggleGroupItem
            key={t}
            value={t}
            className="h-6 min-w-0 gap-1 rounded-full px-2 text-[11px] font-medium text-muted-foreground hover:bg-accent hover:text-foreground data-[state=on]:bg-foreground/[0.09] data-[state=on]:text-foreground"
          >
            {t === 'all' ? 'All'
              : t === 'starred' ? <><Star className="h-3 w-3" />favorites</>
              : SRC_LABELS[t] || t}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>

      {/* Content */}
      {loading ? (
        <div className="flex flex-col gap-2">
          {Array.from({ length: 5 }).map((_, i) => (
            <Skeleton key={i} className="h-14 w-full rounded-md" />
          ))}
        </div>
      ) : filtered.length === 0 ? (
        <div className="text-center py-16 text-muted-foreground">
          <div className="flex justify-center mb-3 opacity-30">
            {query ? <Search className="h-8 w-8" /> : collectionFilter || sourceFilter !== 'all' ? <FolderOpen className="h-8 w-8" /> : <BookOpen className="h-8 w-8" />}
          </div>
          <p className="text-sm font-medium mb-1">
            {query
              ? 'Nothing found'
              : collectionFilter
              ? `${activeCollectionName} is empty`
              : sourceFilter !== 'all'
              ? `No ${SRC_LABELS[sourceFilter] || sourceFilter} entries yet`
              : 'Your knowledge base is empty'}
          </p>
          <p className="text-xs max-w-xs mx-auto">
            {query
              ? 'Try broadening your search or clear the filter.'
              : collectionFilter
              ? 'Drag a result from All entries onto it in the rail to file it here.'
              : sourceFilter !== 'all'
              ? `Capture a ${SRC_LABELS[sourceFilter]} URL to see it here.`
              : 'Click Capture above, paste a URL, or use the browser extension.'}
          </p>
        </div>
      ) : (
        <>
          <div className="flex flex-col -mx-2.5">
            {filtered.map((entry, i) => (
              <div
                key={entry.id}
                data-row={i}
                onClick={() => { setSelected(i); openDetail(entry); }}
                draggable
                onDragStart={(e) => {
                  setDragEntry(entry);
                  e.dataTransfer.effectAllowed = 'copy';
                  e.dataTransfer.setData('text/plain', entry.id);
                }}
                onDragEnd={() => { setDragEntry(null); setDragOver(null); }}
                className={`grid grid-cols-[3.5rem_minmax(0,1fr)_auto] gap-3 items-start px-2.5 py-2.5 rounded-md cursor-pointer transition-colors animate-fade-in ${i === selected ? 'bg-accent' : 'hover:bg-accent'} ${dragEntry?.id === entry.id ? 'opacity-40' : ''}`}
              >
                <Badge
                  variant="outline"
                  className="mt-0.5 h-[18px] justify-center px-1.5 text-[10px] font-medium text-muted-foreground select-none"
                >
                  {SRC_LABELS[entry.source_type] || entry.source_type}
                </Badge>
                <div className="min-w-0">
                  <div className="text-[13px] font-medium leading-snug truncate text-foreground">{entry.title}</div>
                  <div
                    className="text-[12px] text-muted-foreground leading-relaxed line-clamp-2 mt-0.5"
                    dangerouslySetInnerHTML={{ __html: safeSnippet(toPlainText(entry.snippet)) }}
                  />
                  {entry.tags && entry.tags.length > 0 && (
                    <div className="flex gap-1 mt-1.5 flex-wrap">
                      {entry.tags.map(t => (
                        <Badge key={t} variant="secondary" className="px-1.5 py-0 text-[10px] font-normal text-muted-foreground">
                          {t}
                        </Badge>
                      ))}
                    </div>
                  )}
                </div>
                <div className="flex flex-col items-end gap-1 shrink-0">
                  <div className="flex items-center gap-0.5">
                    <Tip label={entry.starred ? 'Remove from favorites' : 'Add to favorites'}>
                      <Button
                        variant="ghost" size="icon"
                        onClick={(e) => { e.stopPropagation(); doToggleStar(entry.id); }}
                        className={`h-6 w-6 ${entry.starred ? 'text-yellow-400 hover:text-yellow-400' : 'text-muted-foreground/70 hover:text-foreground'}`}>
                        <Star className="h-3.5 w-3.5" fill={entry.starred ? 'currentColor' : 'none'} />
                      </Button>
                    </Tip>
                    <Tip label="Add to collection">
                      <Button
                        variant="ghost" size="icon"
                        onClick={(e) => { e.stopPropagation(); openCollections(entry.id); }}
                        className="h-6 w-6 text-muted-foreground/70 hover:text-foreground">
                        <FolderPlus className="h-3.5 w-3.5" />
                      </Button>
                    </Tip>
                  </div>
                  <span className="text-[10px] text-muted-foreground whitespace-nowrap tabular-nums pr-1">
                    {timeAgo(entry.created_at)}
                  </span>
                </div>
              </div>
            ))}
          </div>
          {entries.length >= PER_PAGE && (
            <div className="flex justify-center gap-2 mt-5 pt-4 border-t">
              <Button
                variant="outline" size="sm"
                onClick={() => { const p = Math.max(1, page - 1); setPage(p); fetchEntries(query, p); }}
                disabled={page <= 1}
              >
                Prev
              </Button>
              <span className="text-xs text-muted-foreground flex items-center tabular-nums">
                Page {page}
              </span>
              <Button
                variant="outline" size="sm"
                onClick={() => { const p = page + 1; setPage(p); fetchEntries(query, p); }}
                disabled={entries.length < PER_PAGE}
              >
                Next
              </Button>
            </div>
          )}
        </>
      )}

      {/* Detail dialog */}
      <Dialog open={!!detail} onOpenChange={(open) => { if (!open) { setDetail(null); setDetailContent(null); setRelated(null); } }}>
        <DialogContent className={`${hasSidebar ? 'w-[min(1040px,94vw)]' : 'w-[min(760px,94vw)]'} max-w-none h-[min(720px,88vh)] max-h-[88vh] p-0 gap-0 flex flex-col overflow-hidden`}>
          {detail && (
            <>
              {/* Title bar: title left, actions right, on one 56px line */}
              <div className="flex items-center gap-3 h-14 pl-5 pr-12 border-b shrink-0">
                <DialogTitle className="flex-1 min-w-0 truncate text-[15px] font-medium leading-none">
                  {detail.title}
                </DialogTitle>
                <div className="flex items-center gap-0.5 shrink-0">
                  <Button
                    variant="ghost" size="sm"
                    onClick={() => doToggleStar(detail.id)}
                    className={`h-7 gap-1.5 px-2 text-xs ${detail.starred ? 'text-yellow-400 hover:text-yellow-400' : 'text-muted-foreground hover:text-foreground'}`}
                    title={detail.starred ? 'Remove from favorites' : 'Add to favorites'}>
                    <Star className="h-3.5 w-3.5" fill={detail.starred ? 'currentColor' : 'none'} />
                    {detail.starred ? 'Favorited' : 'Favorite'}
                  </Button>
                  <Button
                    variant="ghost" size="sm"
                    onClick={() => { setEditing(true); setEditTitle(detail.title); setEditContent(detailContent || ''); }}
                    className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground">
                    <Pencil className="h-3.5 w-3.5" /> Edit
                  </Button>
                  <Button
                    variant="ghost" size="sm"
                    onClick={() => setPendingDelete({ kind: 'entry', id: detail.id, label: detail.title })}
                    className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-red-400">
                    <Trash2 className="h-3.5 w-3.5" /> Delete
                  </Button>
                </div>
              </div>

              {/* Metadata: one aligned label/value grid — every label shares a column */}
              <dl className="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-x-4 gap-y-1.5 px-5 py-3.5 border-b text-[12.5px] shrink-0">
                {detail.source_url && (
                  <>
                    <dt className="text-muted-foreground">Source</dt>
                    <dd className="min-w-0">
                      <Tip label={detail.source_url}>
                        <a href={detail.source_url} target="_blank" rel="noopener noreferrer"
                          className="inline-flex items-center gap-1 max-w-full text-primary hover:underline">
                          <span className="truncate">{prettyUrl(detail.source_url)}</span>
                          <ExternalLink className="h-3 w-3 shrink-0" />
                        </a>
                      </Tip>
                    </dd>
                  </>
                )}
                <dt className="text-muted-foreground">Added</dt>
                <dd className="text-foreground/80 tabular-nums">{new Date(detail.created_at).toLocaleString()}</dd>
                <dt className="text-muted-foreground">Origin</dt>
                <dd className="text-foreground/80">
                  {detail.author && detail.author.startsWith('agent:') ? `AI · ${detail.author.slice(6)}` : 'Human capture'}
                  {detail.confidence !== undefined && detail.confidence < 1.0 && (
                    <span className="text-muted-foreground"> · {Math.round(detail.confidence * 100)}% confidence</span>
                  )}
                </dd>
              </dl>

              {/* Body: reading pane; the sidebar appears only when it has content */}
              <div className={`flex-1 min-h-0 grid ${hasSidebar ? 'md:grid-cols-[minmax(0,1fr)_280px]' : ''}`}>
                <ScrollArea className="h-full">
                <div className="px-5 py-5">
                  {editing ? (
                    <div className="flex flex-col gap-2 max-w-[68ch]">
                      <Input value={editTitle} onChange={e => setEditTitle(e.target.value)} placeholder="Title" />
                      <textarea
                        value={editContent}
                        onChange={e => setEditContent(e.target.value)}
                        className="w-full min-h-[240px] bg-transparent border border-input rounded-md p-3 text-[13px] font-mono resize-y"
                        placeholder="Content"
                      />
                      <div className="flex gap-2 justify-end">
                        <Button variant="ghost" size="sm" className="text-xs h-7" onClick={() => setEditing(false)}>Cancel</Button>
                        <Button size="sm" className="text-xs h-7" onClick={async () => {
                          try {
                            await fetch(`${API}/api/entry/${detail.id}`, {
                              method: 'PATCH',
                              headers: { 'Content-Type': 'application/json' },
                              body: JSON.stringify({ title: editTitle, content: editContent }),
                            });
                            setEditing(false);
                            setDetailContent(editContent);
                            setDetail(prev => prev ? { ...prev, title: editTitle } : prev);
                            fetchEntries(query, page);
                            showToast('Saved');
                          } catch { showToast('Error'); }
                        }}>Save</Button>
                      </div>
                    </div>
                  ) : detailContent !== null ? (
                    <div className="max-w-[68ch] text-[13.5px] leading-relaxed text-foreground/85">
                      <ContentBody content={detailContent} sourceType={detail.source_type} />
                    </div>
                  ) : (
                    <div className="flex items-center gap-2 text-xs text-muted-foreground">
                      <span className="h-3 w-3 border-2 border-current border-t-transparent rounded-full animate-spin" />
                      Loading content
                    </div>
                  )}
                </div>
                </ScrollArea>
                {hasSidebar && (
                  <ScrollArea className="h-full border-t md:border-t-0 md:border-l">
                  <div className="px-4 py-5">
                    {(detail.derived_from?.length ?? 0) > 0 && (
                      <section className="pb-4 mb-4 border-b last:border-b-0 last:pb-0 last:mb-0">
                        <h4 className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground/70 mb-2">Provenance</h4>
                        <div className="flex flex-col gap-1.5">
                          {detail.derived_from!.map((src, i) => (
                            <div key={i} className="flex items-center gap-2 text-xs text-muted-foreground min-w-0">
                              <span className="text-primary/70 shrink-0">derived from</span>
                              <a href="#" onClick={(e) => { e.preventDefault(); openDetail({ id: src, title: src, source_url: '', source_type: 'note', created_at: '', snippet: '', starred: false }); }} className="hover:text-foreground truncate">{src}</a>
                            </div>
                          ))}
                        </div>
                      </section>
                    )}
                    {connections.length > 0 && (
                      <section className="pb-4 mb-4 border-b last:border-b-0 last:pb-0 last:mb-0">
                        <h4 className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground/70 mb-2">Connections</h4>
                        <div className="flex flex-col gap-1.5">
                          {connections.map((c, i) => {
                            const other = c.from === detail.id ? c.to : c.from;
                            const kindLabel: Record<string, string> = {
                              supports: 'supports', contradicts: 'contradicts',
                              references: 'references', derived_from: 'derived from',
                            };
                            return (
                              <div key={i} className="flex items-center gap-2 text-xs text-muted-foreground min-w-0">
                                <span className="text-primary/70 shrink-0">{kindLabel[c.kind] || c.kind}</span>
                                <a href="#" onClick={(e) => { e.preventDefault(); openDetail({ id: other, title: other, source_url: '', source_type: 'note', created_at: '', snippet: '', starred: false }); }} className="hover:text-foreground truncate">
                                  {other}
                                </a>
                                {c.note && <span className="text-muted-foreground truncate">— {c.note}</span>}
                              </div>
                            );
                          })}
                        </div>
                      </section>
                    )}
                    {related && related.length > 0 && (
                      <section className="pb-4 mb-4 border-b last:border-b-0 last:pb-0 last:mb-0">
                        <h4 className="text-[10px] font-medium uppercase tracking-wider text-muted-foreground/70 mb-2">Related</h4>
                        <div className="flex flex-col gap-1">
                          {related.map(r => (
                            <div key={r.id} className="relative flex items-center gap-1 group">
                              <a
                                href="#"
                                onClick={(e) => { e.preventDefault(); openDetail(r); }}
                                className="text-[13px] text-muted-foreground hover:text-foreground truncate transition-colors flex-1"
                              >
                                {r.title}
                              </a>
                              <DropdownMenu>
                                <DropdownMenuTrigger asChild>
                                  <Button
                                    variant="ghost" size="icon"
                                    title="Connect this entry to that one"
                                    className="h-6 w-6 shrink-0 text-muted-foreground/70 hover:text-primary"
                                  >
                                    <Link2 className="h-3.5 w-3.5" />
                                  </Button>
                                </DropdownMenuTrigger>
                                <DropdownMenuContent align="end" className="w-36">
                                  <DropdownMenuLabel className="text-[10px] uppercase tracking-wide text-muted-foreground">
                                    Connect as
                                  </DropdownMenuLabel>
                                  {CONNECTION_KINDS.map(k => (
                                    <DropdownMenuItem
                                      key={k.value}
                                      className="text-xs"
                                      onSelect={async () => {
                                        try {
                                          await fetch(`${API}/api/connections`, {
                                            method: 'POST', headers: { 'Content-Type': 'application/json' },
                                            body: JSON.stringify({ from: detail.id, to: r.id, kind: k.value }),
                                          });
                                          const rr = await fetch(`${API}/api/entry/${detail.id}/connections`);
                                          if (rr.ok) setConnections((await rr.json()).connections || []);
                                          showToast(`Connected: ${k.label}`);
                                        } catch { showToast('Error'); }
                                      }}
                                    >
                                      {k.label}
                                    </DropdownMenuItem>
                                  ))}
                                </DropdownMenuContent>
                              </DropdownMenu>
                            </div>
                          ))}
                        </div>
                      </section>
                    )}
                  </div>
                  </ScrollArea>
                )}
              </div>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Collection picker — replaces a native prompt() */}
      <Dialog open={colOpen} onOpenChange={setColOpen}>
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle className="pr-6 text-[15px] font-medium">Collections</DialogTitle>
          </DialogHeader>
          <div className="flex flex-col gap-0.5 -mx-1">
            {collections.map(c => {
              const isMember = colMembers.includes(c.id);
              return (
                <div
                  key={c.id}
                  className="flex items-center gap-2.5 h-8 px-2 rounded-md text-[13px] text-muted-foreground hover:text-foreground hover:bg-accent transition-colors"
                >
                  <Checkbox
                    id={`col-${c.id}`}
                    checked={isMember}
                    onCheckedChange={() => { if (colFor) toggleMembership(c.id, colFor, isMember); }}
                  />
                  <label htmlFor={`col-${c.id}`} className="truncate flex-1 cursor-pointer select-none">
                    {c.name}
                  </label>
                  <span className="text-[10px] text-muted-foreground tabular-nums">{c.count}</span>
                </div>
              );
            })}
            {collections.length === 0 && (
              <p className="px-2 py-1 text-xs text-muted-foreground">No collections yet — create one below.</p>
            )}
          </div>
          <form
            className="flex gap-2 pt-1"
            onSubmit={(e) => { e.preventDefault(); if (colFor) addToCollection(colFor, colName); }}
          >
            <Input
              value={colName}
              onChange={(e) => setColName(e.target.value)}
              placeholder="New collection"
              className="h-8 text-[13px]"
            />
            <Button type="submit" size="sm" className="h-8" disabled={!colName.trim()}>Add</Button>
          </form>
        </DialogContent>
      </Dialog>

      {/* Sync / backup dialog */}
      <Dialog open={syncOpen} onOpenChange={(open) => { if (!open) setSyncOpen(false); }}>
        <DialogContent className="max-w-sm">
          <DialogHeader>
            <DialogTitle className="text-[15px] font-medium">Backup &amp; sync</DialogTitle>
          </DialogHeader>
          <div className="space-y-3">
            {!syncConfigured ? (
              <form onSubmit={doSyncAccount} className="flex flex-col gap-2">
                <p className="text-xs text-muted-foreground">
                  Connect to a Pliny sync server to back up your knowledge with
                  zero-knowledge encryption (your data is encrypted before it leaves
                  this device).
                </p>
                <Input type="email" value={syncEmail} onChange={e => setSyncEmail(e.target.value)} placeholder="Email" autoFocus />
                <Input type="url" value={syncServerUrl} onChange={e => setSyncServerUrl(e.target.value)} placeholder="https://sync.pliny.app" />
                <Input type="password" value={syncPassword} onChange={e => setSyncPassword(e.target.value)} placeholder="Password (never stored)" />
                <Button type="submit" disabled={syncing} size="sm" className="self-end">
                  {syncing ? 'Connecting...' : 'Connect'}
                </Button>
              </form>
            ) : (
              <div className="flex flex-col gap-2">
                <p className="text-xs text-muted-foreground">
                  Sync account connected. Enter your password to back up or restore.
                </p>
                <Input type="password" value={syncPassword} onChange={e => setSyncPassword(e.target.value)} placeholder="Password" />
                <div className="flex gap-2 justify-end">
                  <Button variant="outline" size="sm" disabled={syncing} onClick={() => doSync('backup')}>
                    {syncing ? 'Working...' : 'Backup now'}
                  </Button>
                  <Button variant="outline" size="sm" disabled={syncing} onClick={() => doSync('restore')}>
                    Restore
                  </Button>
                </div>
              </div>
            )}
          </div>
        </DialogContent>
      </Dialog>

      {/* Destructive confirmation: the native confirm() was the last browser primitive. */}
      <AlertDialog open={!!pendingDelete} onOpenChange={(o) => { if (!o) setPendingDelete(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle className="text-[15px] font-medium">
              {pendingDelete?.kind === 'collection' ? 'Delete this collection?' : 'Delete this entry?'}
            </AlertDialogTitle>
            <AlertDialogDescription className="text-[13px] text-muted-foreground">
              {pendingDelete?.kind === 'collection'
                ? `“${pendingDelete.label}” will be deleted. ${pendingDelete.note ?? ''}`
                : `“${pendingDelete?.label}” will be removed from your knowledge base. This cannot be undone.`}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (!pendingDelete) return;
                if (pendingDelete.kind === 'collection') deleteCollection(pendingDelete.id);
                else deleteEntry(pendingDelete.id);
              }}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      </div>
      </main>
      </SidebarProvider>
      <Toaster theme={theme} position="bottom-center" />
    </TooltipProvider>
  );
}
