(function () {
  const DATA = window.NOVA_DATA;

  const ICONS = {
    arrowRight: '<svg class="btn-icon btn-icon-arrow" viewBox="0 0 20 20" fill="none" aria-hidden="true"><path d="M4.5 10h11m0 0-4.25-4.25M15.5 10l-4.25 4.25" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    sun: '<svg width="18" height="18" viewBox="0 0 20 20" fill="none" aria-hidden="true"><circle cx="10" cy="10" r="3.5" stroke="currentColor" stroke-width="1.65"/><path d="M10 2.5v2m0 11v2m7.5-7.5h-2m-11 0h-2m12.8-5.3-1.4 1.4m-7.8 7.8-1.4 1.4m10.6 0-1.4-1.4M6.1 6.1 4.7 4.7" stroke="currentColor" stroke-width="1.65" stroke-linecap="round"/></svg>',
    moon: '<svg width="18" height="18" viewBox="0 0 20 20" fill="none" aria-hidden="true"><path d="M16.2 12.6A6.5 6.5 0 0 1 7.4 3.8a6.5 6.5 0 1 0 8.8 8.8Z" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    menu: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" aria-hidden="true"><path d="M3.5 6.25h13M3.5 13.75h13" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/></svg>',
    close: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" aria-hidden="true"><path d="m5 5 10 10M15 5 5 15" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/></svg>',
    brandMark: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M5 19V5h3.2l7.6 9.8V5H19v14h-3.1L8.2 9.1V19H5Z" fill="currentColor"/><rect x="16" y="5" width="3" height="3" fill="var(--accent-solid)"/></svg>'
  };

  function getStoredTheme() {
    try {
      return localStorage.getItem('nova-theme');
    } catch {
      return null;
    }
  }

  function getEffectiveTheme() {
    const explicit = document.documentElement.getAttribute('data-theme');
    if (explicit === 'dark' || explicit === 'light') return explicit;
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }

  function applyTheme(theme) {
    document.documentElement.setAttribute('data-theme', theme);
    try {
      localStorage.setItem('nova-theme', theme);
    } catch {
      /* ignore storage restrictions */
    }
    const toggle = document.querySelector('[data-theme-toggle]');
    if (toggle) {
      const next = theme === 'dark' ? 'light' : 'dark';
      toggle.setAttribute('aria-label', `Switch to ${next} mode`);
      toggle.setAttribute('title', `Switch to ${next} mode`);
      toggle.innerHTML = theme === 'dark' ? ICONS.sun : ICONS.moon;
    }
  }

  function mountHeader() {
    const mount = document.getElementById('site-header');
    if (!mount) return;
    const current = document.body.dataset.page || 'home';

    const desktopLinks = DATA.nav
      .map((item) => {
        const currentAttr = item.id === current ? ' aria-current="page"' : '';
        return `<li><a class="nav-link" href="${item.href}"${currentAttr}>${item.label}</a></li>`;
      })
      .join('');

    const mobileLinks = DATA.nav
      .map((item) => {
        const currentAttr = item.id === current ? ' aria-current="page"' : '';
        return `<li><a class="mobile-nav-link" href="${item.href}"${currentAttr}><span>${item.label}</span></a></li>`;
      })
      .join('');

    const effectiveTheme = getEffectiveTheme();

    mount.className = 'site-header';
    mount.innerHTML = `
      <div class="container header-inner">
        <a class="brand" href="index.html" aria-label="Nova Studio home">
          <span class="brand-mark">${ICONS.brandMark}</span>
          <span>Nova Studio</span>
        </a>
        <nav class="nav-desktop" aria-label="Primary navigation">
          <ul class="nav-desktop" style="display:flex">${desktopLinks}</ul>
        </nav>
        <div class="header-actions">
          <button
            type="button"
            class="icon-btn"
            data-theme-toggle
            aria-label="Switch to ${effectiveTheme === 'dark' ? 'light' : 'dark'} mode"
            title="Switch to ${effectiveTheme === 'dark' ? 'light' : 'dark'} mode"
          >
            ${effectiveTheme === 'dark' ? ICONS.sun : ICONS.moon}
          </button>
          <a class="btn btn-primary btn-sm header-cta" href="contact.html">
            <span>Start a project</span>
          </a>
          <button
            type="button"
            class="icon-btn mobile-menu-toggle"
            data-menu-toggle
            aria-expanded="false"
            aria-controls="mobile-nav-panel"
            aria-label="Open navigation menu"
          >
            ${ICONS.menu}
          </button>
        </div>
      </div>
      <div id="mobile-nav-panel" class="mobile-nav-panel" hidden>
        <nav class="container" aria-label="Mobile navigation">
          <ul class="mobile-nav-list">${mobileLinks}</ul>
          <div class="mobile-nav-cta">
            <a class="btn btn-primary btn-block" href="contact.html">
              <span>Start a project</span>
              ${ICONS.arrowRight}
            </a>
          </div>
        </nav>
      </div>
    `;

    const themeBtn = mount.querySelector('[data-theme-toggle]');
    themeBtn.addEventListener('click', () => {
      const next = getEffectiveTheme() === 'dark' ? 'light' : 'dark';
      applyTheme(next);
    });

    const menuBtn = mount.querySelector('[data-menu-toggle]');
    const panel = mount.querySelector('#mobile-nav-panel');
    menuBtn.addEventListener('click', () => {
      const open = menuBtn.getAttribute('aria-expanded') === 'true';
      menuBtn.setAttribute('aria-expanded', String(!open));
      menuBtn.setAttribute('aria-label', open ? 'Open navigation menu' : 'Close navigation menu');
      menuBtn.innerHTML = open ? ICONS.menu : ICONS.close;
      panel.hidden = open;
    });

    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && !panel.hidden) {
        menuBtn.setAttribute('aria-expanded', 'false');
        menuBtn.setAttribute('aria-label', 'Open navigation menu');
        menuBtn.innerHTML = ICONS.menu;
        panel.hidden = true;
        menuBtn.focus();
      }
    });
  }

  function mountFooter() {
    const mount = document.getElementById('site-footer');
    if (!mount) return;
    const year = new Date().getFullYear();

    mount.className = 'site-footer';
    mount.innerHTML = `
      <div class="container">
        <div class="footer-grid">
          <div>
            <a class="brand" href="index.html">
              <span class="brand-mark">${ICONS.brandMark}</span>
              <span>Nova Studio</span>
            </a>
            <p class="footer-tagline">${DATA.brand.tagline}</p>
          </div>
          <div>
            <h2 class="footer-heading">Navigation</h2>
            <ul class="footer-links">
              ${DATA.nav.map((item) => `<li><a class="footer-link" href="${item.href}">${item.label}</a></li>`).join('')}
            </ul>
          </div>
          <div>
            <h2 class="footer-heading">Capabilities</h2>
            <ul class="footer-links">
              ${DATA.services.map((s) => `<li><a class="footer-link" href="services.html#${s.id}">${s.name}</a></li>`).join('')}
            </ul>
          </div>
          <div>
            <h2 class="footer-heading">Studio</h2>
            <ul class="footer-links">
              <li><a class="footer-link" href="mailto:${DATA.brand.email}">${DATA.brand.email}</a></li>
              <li><a class="footer-link" href="tel:+15035550194">${DATA.brand.phone}</a></li>
              <li><span class="footer-link">${DATA.brand.addressLine1}</span></li>
              <li><span class="footer-link">${DATA.brand.addressLine2}</span></li>
            </ul>
          </div>
        </div>
        <div class="footer-bottom">
          <p>&copy; ${year} Nova Studio LLC. All rights reserved.</p>
          <p>Portland, Oregon</p>
        </div>
      </div>
    `;
  }

  function createProjectCard(project, options = {}) {
    const wideClass = options.wide ? ' project-card-wide' : '';
    const loadingAttr = options.eager ? 'fetchpriority="high"' : 'loading="lazy"';
    const article = document.createElement('article');
    article.className = `project-card${wideClass}`;
    article.dataset.category = project.category;

    article.innerHTML = `
      <button type="button" class="project-card-trigger" data-open-project="${project.id}" aria-label="View case study for ${project.title}">
        <div class="media-frame project-card-media">
          <img src="${project.image}" alt="${project.alt}" width="1200" height="900" decoding="async" ${loadingAttr}>
        </div>
        <div class="project-card-meta">
          <span class="badge">${project.categoryLabel}</span>
          <span class="mono tabular" style="font-size:var(--text-xs);color:var(--ink-tertiary)">${project.year}</span>
        </div>
        <h3 class="project-card-title">${project.title}</h3>
        <p class="project-card-summary">${project.summary}</p>
      </button>
    `;
    return article;
  }

  function createCaseStudyDialog() {
    let dialog = document.getElementById('case-study-dialog');
    if (dialog) return dialog;

    dialog = document.createElement('dialog');
    dialog.id = 'case-study-dialog';
    dialog.className = 'case-dialog';
    dialog.setAttribute('aria-labelledby', 'case-dialog-title');
    dialog.setAttribute('closedby', 'any');
    document.body.appendChild(dialog);

    let lastTrigger = null;

    dialog.addEventListener('close', () => {
      if (lastTrigger && typeof lastTrigger.focus === 'function') {
        lastTrigger.focus();
      }
    });

    dialog.addEventListener('click', (event) => {
      if (event.target === dialog) {
        dialog.close();
      }
    });

    window.NOVA_OPEN_PROJECT = function (projectId, triggerEl) {
      const idx = DATA.projects.findIndex((p) => p.id === projectId);
      if (idx === -1) return;
      const project = DATA.projects[idx];
      const nextProject = DATA.projects[(idx + 1) % DATA.projects.length];
      if (triggerEl) lastTrigger = triggerEl;

      dialog.innerHTML = `
        <div class="case-dialog-head">
          <div style="display:flex;align-items:center;gap:var(--space-3);min-width:0">
            <span class="badge badge-accent">${project.categoryLabel}</span>
            <h2 id="case-dialog-title" style="font-size:var(--text-xl);line-height:var(--leading-snug)">${project.title}</h2>
          </div>
          <button type="button" class="icon-btn" data-dialog-close aria-label="Close case study">
            ${ICONS.close}
          </button>
        </div>
        <div class="case-dialog-body">
          <div class="media-frame case-dialog-media">
            <img src="${project.image}" alt="${project.alt}" width="1200" height="675">
          </div>
          <div class="case-dialog-grid">
            <div style="display:grid;gap:var(--space-6);align-content:start">
              <div>
                <h3 class="eyebrow" style="margin-block-end:var(--space-2)">Challenge</h3>
                <p style="color:var(--ink-secondary)">${project.challenge}</p>
              </div>
              <div>
                <h3 class="eyebrow" style="margin-block-end:var(--space-2)">Approach</h3>
                <p style="color:var(--ink-secondary)">${project.solution}</p>
              </div>
              <div>
                <h3 class="eyebrow" style="margin-block-end:var(--space-2)">Measured Outcome</h3>
                <p style="color:var(--ink-primary);font-weight:var(--weight-medium)">${project.outcome}</p>
              </div>
            </div>
            <aside class="case-facts" aria-label="Project facts">
              <div class="case-fact-row">
                <span class="case-fact-label">Client</span>
                <span class="case-fact-value">${project.client}</span>
              </div>
              <div class="case-fact-row">
                <span class="case-fact-label">Year</span>
                <span class="case-fact-value tabular">${project.year}</span>
              </div>
              <div class="case-fact-row">
                <span class="case-fact-label">Deliverables</span>
                <ul class="deliverables-list" style="margin-block-start:var(--space-2)">
                  ${project.deliverables.map((d) => `<li class="deliverables-item"><span class="deliverables-bullet" aria-hidden="true"></span><span>${d}</span></li>`).join('')}
                </ul>
              </div>
            </aside>
          </div>
        </div>
        <div class="case-dialog-foot">
          <a class="btn btn-primary btn-sm" href="contact.html?service=${encodeURIComponent(project.categoryLabel)}">
            <span>Discuss a similar project</span>
            ${ICONS.arrowRight}
          </a>
          <button type="button" class="btn btn-secondary btn-sm" data-next-project="${nextProject.id}">
            <span>Next: ${nextProject.title}</span>
            ${ICONS.arrowRight}
          </button>
        </div>
      `;

      dialog.querySelector('[data-dialog-close]').addEventListener('click', () => dialog.close());
      dialog.querySelector('[data-next-project]').addEventListener('click', () => {
        window.NOVA_OPEN_PROJECT(nextProject.id, lastTrigger);
        dialog.scrollTop = 0;
      });

      if (!dialog.open) dialog.showModal();
    };

    return dialog;
  }

  function initRevealObserver() {
    document.documentElement.classList.add('js-ready');
    const items = document.querySelectorAll('[data-reveal]');
    if (!items.length) return;

    if (!('IntersectionObserver' in window) || window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      items.forEach((el) => el.classList.add('is-visible'));
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            entry.target.classList.add('is-visible');
            observer.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.08, rootMargin: '0px 0px -24px 0px' }
    );

    items.forEach((el) => observer.observe(el));
  }

  window.NOVA_UI = {
    ICONS,
    mountHeader,
    mountFooter,
    createProjectCard,
    createCaseStudyDialog,
    initRevealObserver,
    getStoredTheme
  };
})();
