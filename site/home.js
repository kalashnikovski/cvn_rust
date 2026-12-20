const menuButton = document.getElementById('menu-toggle');
const nav = document.getElementById('primary-nav');
menuButton.addEventListener('click', () => {
  const isOpen = nav.classList.toggle('open');
  menuButton.setAttribute('aria-expanded', String(isOpen));
  menuButton.setAttribute('aria-label', isOpen ? 'Close navigation' : 'Open navigation');
});
nav.querySelectorAll('a').forEach((link) => link.addEventListener('click', () => {
  nav.classList.remove('open');
  menuButton.setAttribute('aria-expanded', 'false');
  menuButton.setAttribute('aria-label', 'Open navigation');
}));
document.getElementById('year').textContent = new Date().getFullYear();


// Ask each seed for its newest block, directly from this browser, as the
// Explorer page does (explorer/explorer.js). Every 30 seconds.
const SEED_DOMAIN = 'covenantstandard.online';
const SEEDS = [
  ['Singapore', 'singapore'],
  ['Atlanta', 'atlanta'],
  ['Los Angeles', 'losangeles'],
  ['Toronto', 'toronto'],
  ['Amsterdam', 'amsterdam'],
  ['Mumbai', 'mumbai']
];
const pulseStatus = document.getElementById('pulse-status');
const seedTableBody = document.getElementById('seed-table-body');
const pulseFields = {
  seeds: document.getElementById('pulse-seeds'),
  seedsNote: document.getElementById('pulse-seeds-note'),
  height: document.getElementById('pulse-height'),
  agreement: document.getElementById('pulse-agreement'),
  agreementNote: document.getElementById('pulse-agreement-note'),
  updated: document.getElementById('pulse-updated'),
  footnote: document.getElementById('pulse-footnote')
};

function setPulseState(label, mode) {
  pulseStatus.className = `pulse-live${mode ? ` ${mode}` : ''}`;
  pulseStatus.replaceChildren();
  const dot = document.createElement('i');
  pulseStatus.append(dot, document.createTextNode(` ${label}`));
}

function askSeed(seed) {
  const stop = new AbortController();
  const timer = window.setTimeout(() => stop.abort(), 8000);
  return fetch(`https://${seed[1]}.${SEED_DOMAIN}/block`, { signal: stop.signal, cache: 'no-store' })
    .then((reply) => reply.json())
    .then((data) => {
      if (typeof data.current_height !== 'number' || typeof data.block_hash !== 'string') throw new Error('unexpected reply');
      return {
        seed: seed[0],
        height: data.current_height,
        block: data.block_hash,
        races: typeof data.races === 'number' ? String(data.races) : '–'
      };
    })
    .catch(() => ({ seed: seed[0], height: null, block: null, races: '–' }))
    .then((row) => { window.clearTimeout(timer); return row; });
}

function renderSeedData(rows) {
  const answered = rows.filter((row) => row.height !== null);
  seedTableBody.replaceChildren();
  rows.forEach((row) => {
    const tr = document.createElement('tr');
    const name = document.createElement('td');
    const height = document.createElement('td');
    const block = document.createElement('td');
    const races = document.createElement('td');
    if (row.height !== null) {
      const dot = document.createElement('span');
      dot.className = 'seed-ok';
      name.append(dot);
      height.textContent = row.height.toLocaleString('en');
      block.textContent = `${row.block.slice(0, 16)}…`;
      block.title = row.block;
    } else {
      height.textContent = 'no answer';
      block.textContent = '–';
    }
    name.append(document.createTextNode(row.seed));
    races.textContent = row.races;
    tr.append(name, height, block, races);
    seedTableBody.append(tr);
  });
  pulseFields.updated.textContent = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', second: '2-digit' }).format(new Date());
  pulseFields.seeds.textContent = `${answered.length} / ${rows.length}`;
  if (answered.length === 0) {
    pulseFields.seedsNote.textContent = 'No seed answered just now';
    pulseFields.height.textContent = '—';
    pulseFields.agreement.textContent = '—';
    pulseFields.agreementNote.textContent = 'Nothing to compare';
    pulseFields.footnote.textContent = 'None of the seeds answered just now. They may be restarting, or your connection may be blocking them. The full Explorer asks them the same way.';
    setPulseState('NO SEED ANSWERED', 'is-warn');
    return;
  }
  const highest = Math.max(...answered.map((row) => row.height));
  const atTop = answered.filter((row) => row.height === highest);
  const sameBlock = atTop.every((row) => row.block === atTop[0].block);
  const farBehind = answered.filter((row) => highest - row.height > 2).length;
  pulseFields.seedsNote.textContent = `${answered.length} of ${rows.length} seeds answered`;
  pulseFields.height.textContent = highest.toLocaleString('en');
  if (!sameBlock) {
    pulseFields.agreement.textContent = 'RACE';
    pulseFields.agreementNote.textContent = 'Two blocks compete; the next block settles it';
  } else if (farBehind > 0) {
    pulseFields.agreement.textContent = 'CHECK';
    pulseFields.agreementNote.textContent = `${farBehind} more than two blocks behind`;
  } else {
    pulseFields.agreement.textContent = 'IN SYNC';
    pulseFields.agreementNote.textContent = 'Same newest block at the top height';
  }
  pulseFields.footnote.textContent = 'Each seed is asked directly from your browser, every 30 seconds. A seed that is a block behind for a moment is normal. "Races" counts the heights at which that seed saw two valid blocks compete, since it last started.';
  setPulseState('LIVE SEED DATA', sameBlock && farBehind === 0 && answered.length === rows.length ? 'is-live' : 'is-warn');
}

function readSeeds() {
  Promise.all(SEEDS.map(askSeed)).then(renderSeedData);
}
readSeeds();
window.setInterval(readSeeds, 30000);

// Set targetDate only after the project publishes an official launch date/time.
// The CVN Testnet start is announced as a future Bitcoin block height.
// It is Bitcoin block 982,000, named on 20 December 2026. A block's hour
// cannot be known beforehand, so targetDate stays null: a countdown to the
// second would promise what nobody can.
// For a later Mainnet tracker, change milestone to "MAINNET" and set its official date.
const LAUNCH_CONFIG = {
  milestone: 'TESTNET',
  targetDate: null,
  bitcoinAnchorHeight: 982000
};

const countdownElements = {
  days: document.getElementById('countdown-days'),
  hours: document.getElementById('countdown-hours'),
  minutes: document.getElementById('countdown-minutes'),
  seconds: document.getElementById('countdown-seconds')
};
const countdownStatus = document.getElementById('countdown-status');
const countdownDate = document.getElementById('countdown-date');
const milestone = String(LAUNCH_CONFIG.milestone || 'TESTNET').toUpperCase();
document.getElementById('countdown-title').textContent = `${milestone} LAUNCH COUNTDOWN`;
document.getElementById('terminal-phase').textContent = milestone;
document.getElementById('terminal-command-phase').textContent = milestone.toLowerCase();

const target = LAUNCH_CONFIG.targetDate ? new Date(LAUNCH_CONFIG.targetDate) : null;
const validTarget = target && !Number.isNaN(target.getTime());

function updateCountdown() {
  if (!validTarget) {
    Object.values(countdownElements).forEach((element) => { element.textContent = 'TBA'; });
    countdownStatus.textContent = LAUNCH_CONFIG.bitcoinAnchorHeight ? 'ANCHOR PUBLISHED' : 'ANCHOR PENDING';
    countdownDate.textContent = LAUNCH_CONFIG.bitcoinAnchorHeight
      ? `BITCOIN ANCHOR: Height #${Number(LAUNCH_CONFIG.bitcoinAnchorHeight).toLocaleString()}.`
      : 'BITCOIN ANCHOR: Height not announced yet.';
    return;
  }

  const remaining = Math.max(0, target.getTime() - Date.now());
  const totalSeconds = Math.floor(remaining / 1000);
  const days = Math.floor(totalSeconds / 86400);
  const hours = Math.floor((totalSeconds % 86400) / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  countdownElements.days.textContent = String(days).padStart(2, '0');
  countdownElements.hours.textContent = String(hours).padStart(2, '0');
  countdownElements.minutes.textContent = String(minutes).padStart(2, '0');
  countdownElements.seconds.textContent = String(seconds).padStart(2, '0');
  countdownStatus.textContent = remaining > 0 ? 'COUNTING DOWN' : 'MILESTONE REACHED';
  const formattedDate = new Intl.DateTimeFormat(undefined, {
    dateStyle: 'medium', timeStyle: 'short', timeZoneName: 'short'
  }).format(target);
  countdownDate.textContent = `SCHEDULED TIME: ${formattedDate}`;
}

updateCountdown();
if (validTarget) window.setInterval(updateCountdown, 1000);


// Cursor aura, pointer spotlights, subtle terminal tilt and reading progress.
const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const finePointer = window.matchMedia('(hover: hover) and (pointer: fine)').matches;
const cursorAura = document.getElementById('cursor-aura');
const progressBar = document.getElementById('scroll-progress');

if (progressBar) {
  let ticking = false;
  const updateProgress = () => {
    const scrollable = document.documentElement.scrollHeight - window.innerHeight;
    const progress = scrollable > 0 ? (window.scrollY / scrollable) * 100 : 0;
    progressBar.style.width = `${Math.max(0, Math.min(100, progress))}%`;
    ticking = false;
  };
  window.addEventListener('scroll', () => {
    if (!ticking) {
      window.requestAnimationFrame(updateProgress);
      ticking = true;
    }
  }, { passive: true });
  updateProgress();
}

if (finePointer && !reducedMotion) {
  document.body.classList.add('cursor-active');
  let auraFrame = 0;
  document.addEventListener('pointermove', (event) => {
    if (!cursorAura) return;
    if (auraFrame) cancelAnimationFrame(auraFrame);
    auraFrame = requestAnimationFrame(() => {
      cursorAura.style.transform = `translate3d(${event.clientX}px,${event.clientY}px,0) translate(-50%,-50%)`;
    });
  }, { passive: true });

  const pointerCards = document.querySelectorAll('.principle,.roadmap-card,.spec-card,.resource-card,.trust-card,.pulse-shell,.terminal-window');
  pointerCards.forEach((card) => {
    card.classList.add('cursor-card');
    card.addEventListener('pointermove', (event) => {
      const rect = card.getBoundingClientRect();
      const x = event.clientX - rect.left;
      const y = event.clientY - rect.top;
      card.style.setProperty('--spot-x', `${x}px`);
      card.style.setProperty('--spot-y', `${y}px`);
      if (card.classList.contains('roadmap-card') || card.classList.contains('principle') || card.classList.contains('spec-card') || card.classList.contains('resource-card') || card.classList.contains('trust-card')) {
        const nx = (x / Math.max(rect.width, 1) - .5);
        const ny = (y / Math.max(rect.height, 1) - .5);
        card.style.setProperty('--rx', `${(-ny * 2.2).toFixed(2)}deg`);
        card.style.setProperty('--ry', `${(nx * 2.2).toFixed(2)}deg`);
        card.style.setProperty('--lift', '-3px');
      }
    }, { passive: true });
    card.addEventListener('pointerleave', () => {
      card.style.setProperty('--rx', '0deg');
      card.style.setProperty('--ry', '0deg');
      card.style.setProperty('--lift', '0px');
    });
  });

  const terminalStage = document.querySelector('.terminal-stage');
  const terminalWindow = document.querySelector('.terminal-window');
  if (terminalStage && terminalWindow) {
    terminalStage.addEventListener('pointermove', (event) => {
      const rect = terminalStage.getBoundingClientRect();
      const nx = (event.clientX - rect.left) / rect.width - .5;
      const ny = (event.clientY - rect.top) / rect.height - .5;
      terminalWindow.style.setProperty('--terminal-rx', `${(-ny * 5).toFixed(2)}deg`);
      terminalWindow.style.setProperty('--terminal-ry', `${(nx * 5).toFixed(2)}deg`);
      terminalWindow.style.setProperty('--terminal-lift', '-3px');
    }, { passive: true });
    terminalStage.addEventListener('pointerleave', () => {
      terminalWindow.style.setProperty('--terminal-rx', '0deg');
      terminalWindow.style.setProperty('--terminal-ry', '0deg');
      terminalWindow.style.setProperty('--terminal-lift', '0px');
    });
  }
}

// Reveal major content groups as they enter the viewport.
const revealTargets = document.querySelectorAll(
  '.section-head, .pulse-shell, .principles, .roadmap-grid, .roadmap-note, .spec-aside, .spec-grid, .resources, .trust-grid, .review-status, .safety-panel'
);
if (!reducedMotion && 'IntersectionObserver' in window) {
  const revealObserver = new IntersectionObserver((entries, observer) => {
    entries.forEach((entry) => {
      if (entry.isIntersecting) {
        entry.target.classList.add('is-visible');
        observer.unobserve(entry.target);
      }
    });
  }, { threshold: 0.12, rootMargin: '0px 0px -35px 0px' });
  revealTargets.forEach((element) => {
    element.classList.add('reveal-ready');
    revealObserver.observe(element);
  });
}

// Mark the navigation destination currently in view.
if ('IntersectionObserver' in window) {
  const navLinks = Array.from(document.querySelectorAll('.nav-links a[href^="#"]'));
  const sectionObserver = new IntersectionObserver((entries) => {
    entries.forEach((entry) => {
      if (!entry.isIntersecting) return;
      navLinks.forEach((link) => {
        if (link.getAttribute('href') === `#${entry.target.id}`) {
          link.setAttribute('aria-current', 'location');
        } else {
          link.removeAttribute('aria-current');
        }
      });
    });
  }, { rootMargin: '-22% 0px -68% 0px' });
  ['network','roadmap','principles','resources','trust'].forEach((id) => {
    const section = document.getElementById(id);
    if (section) sectionObserver.observe(section);
  });
}
