(function () {
  var ICONS = {
    arrowRight:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="m13 6 6 6-6 6"/></svg>',
    arrowUpRight:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 17 17 7"/><path d="M8 7h9v9"/></svg>',
    menu:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M4 7h16"/><path d="M4 12h16"/><path d="M4 17h16"/></svg>',
    close:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12"/><path d="M18 6 6 18"/></svg>',
    sun:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>',
    moon:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>',
    check:
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>',
    brand:
      '<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M5.5 18.5v-13h2.8l7.4 9.2V5.5h2.8v13h-2.7l-7.5-9.3v9.3H5.5Z" fill="currentColor"/></svg>'
  };

  function escapeHtml(value) {
    return String(value)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function getResolvedTheme() {
    var explicit = document.documentElement.dataset.theme;
    if (explicit === 'light' || explicit === 'dark') {
      return explicit;
    }
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches
      ? 'dark'
      : 'light';
  }

  function applyTheme(next) {
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem('nova-theme', next);
    } catch (e) {
      /* Storage unavailable */
    }
    var buttons = document.querySelectorAll('[data-theme-toggle]');
    buttons.forEach(function (btn) {
      var isDark = next === 'dark';
      btn.setAttribute('aria-pressed', String(isDark));
      btn.setAttribute('aria-label', isDark ? 'Switch to light theme' : 'Switch to dark theme');
      btn.innerHTML = isDark ? ICONS.sun : ICONS.moon;
    });
  }

  /* Toast notification helper */
  var toastTimer = null;
  function showToast(message) {
    var region = document.getElementById('nova-toast-region');
    if (!region) {
      region = document.createElement('div');
      region.id = 'nova-toast-region';
      region.className = 'toast-region';
      region.setAttribute('role', 'status');
      region.setAttribute('aria-live', 'polite');
      document.body.appendChild(region);
    }
    region.innerHTML = '<div class="toast-pill">' + escapeHtml(message) + '</div>';
    var pill = region.firstElementChild;
    requestAnimationFrame(function () {
      pill.classList.add('is-shown');
    });
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () {
      pill.classList.remove('is-shown');
    }, 3200);
  }

  /* Shared Navigation Header Component */
  function mountHeader() {
    var slot = document.getElementById('site-header');
    if (!slot || !window.NOVA_DATA) return;
    var activePage = slot.dataset.page || 'home';
    var currentTheme = getResolvedTheme();
    var isDark = currentTheme === 'dark';

    var desktopLinks = window.NOVA_DATA.nav
      .map(function (item) {
        var current = item.id === activePage ? ' aria-current="page"' : '';
        return '<a class="nav-link" href="' + item.href + '"' + current + '>' + item.label + '</a>';
      })
      .join('');

    var drawerLinks = window.NOVA_DATA.nav
      .map(function (item) {
        var current = item.id === activePage ? ' aria-current="page"' : '';
        return (
          '<a class="drawer-link" href="' +
          item.href +
          '"' +
          current +
          '><span>' +
          item.label +
          '</span>' +
          ICONS.arrowRight +
          '</a>'
        );
      })
      .join('');

    slot.className = 'site-header';
    slot.innerHTML =
      '<div class="container header-inner">' +
      '  <a class="brand-mark" href="index.html" aria-label="Nova Studio home">' +
      '    <span class="brand-glyph">' +
      ICONS.brand +
      '</span>' +
      '    <span>Nova Studio</span>' +
      '  </a>' +
      '  <nav class="nav-desktop" aria-label="Primary navigation">' +
      desktopLinks +
      '  </nav>' +
      '  <div class="header-actions">' +
      '    <button type="button" class="btn btn-icon" data-theme-toggle aria-pressed="' +
      String(isDark) +
      '" aria-label="' +
      (isDark ? 'Switch to light theme' : 'Switch to dark theme') +
      '">' +
      (isDark ? ICONS.sun : ICONS.moon) +
      '</button>' +
      '    <a class="btn btn-primary btn-sm header-cta" href="contact.html">Start a project</a>' +
      '    <button type="button" class="btn btn-icon nav-menu-btn" data-menu-open aria-label="Open navigation menu" aria-controls="mobile-nav-drawer" aria-expanded="false">' +
      ICONS.menu +
      '</button>' +
      '  </div>' +
      '</div>' +
      '<dialog id="mobile-nav-drawer" class="mobile-drawer" aria-label="Site navigation">' +
      '  <div class="drawer-head">' +
      '    <a class="brand-mark" href="index.html">' +
      '      <span class="brand-glyph">' +
      ICONS.brand +
      '</span>' +
      '      <span>Nova Studio</span>' +
      '    </a>' +
      '    <button type="button" class="btn btn-icon" data-menu-close aria-label="Close navigation menu">' +
      ICONS.close +
      '</button>' +
      '  </div>' +
      '  <nav class="drawer-nav" aria-label="Mobile navigation">' +
      drawerLinks +
      '  </nav>' +
      '  <div class="drawer-foot">' +
      '    <a class="btn btn-primary" href="contact.html">Start a project</a>' +
      '    <p class="mono-label">Austin, TX / hello@novastudio.design</p>' +
      '  </div>' +
      '</dialog>';

    var themeBtn = slot.querySelector('[data-theme-toggle]');
    if (themeBtn) {
      themeBtn.addEventListener('click', function () {
        var next = getResolvedTheme() === 'dark' ? 'light' : 'dark';
        applyTheme(next);
        showToast(next === 'dark' ? 'Dark theme enabled' : 'Light theme enabled');
      });
    }

    var drawer = document.getElementById('mobile-nav-drawer');
    var openBtn = slot.querySelector('[data-menu-open]');
    var closeBtn = slot.querySelector('[data-menu-close]');

    if (drawer && openBtn && closeBtn) {
      openBtn.addEventListener('click', function () {
        drawer.showModal();
        openBtn.setAttribute('aria-expanded', 'true');
      });

      closeBtn.addEventListener('click', function () {
        drawer.close();
      });

      drawer.addEventListener('click', function (event) {
        if (event.target === drawer) {
          drawer.close();
        }
      });

      drawer.addEventListener('close', function () {
        openBtn.setAttribute('aria-expanded', 'false');
        openBtn.focus();
      });
    }
  }

  /* Shared Footer Component */
  function mountFooter() {
    var slot = document.getElementById('site-footer');
    if (!slot || !window.NOVA_DATA) return;

    var pageLinks = window.NOVA_DATA.nav
      .map(function (item) {
        return '<li><a class="footer-link" href="' + item.href + '">' + item.label + '</a></li>';
      })
      .join('');

    var serviceLinks = window.NOVA_DATA.services
      .map(function (svc) {
        return (
          '<li><a class="footer-link" href="services.html#' +
          svc.id +
          '">' +
          svc.name +
          '</a></li>'
        );
      })
      .join('');

    slot.className = 'site-footer';
    slot.innerHTML =
      '<div class="container">' +
      '  <div class="footer-grid">' +
      '    <div class="footer-brand">' +
      '      <a class="brand-mark" href="index.html">' +
      '        <span class="brand-glyph">' +
      ICONS.brand +
      '</span>' +
      '        <span>Nova Studio</span>' +
      '      </a>' +
      '      <p class="project-card-summary">Independent digital agency designing brand systems, web products, and resilient front-end architecture in Austin, Texas.</p>' +
      '      <form class="newsletter-form" id="footer-newsletter" novalidate>' +
      '        <label class="form-label" for="newsletter-email">Quarterly studio dispatch</label>' +
      '        <div class="newsletter-inline">' +
      '          <input class="form-input" id="newsletter-email" name="email" type="email" autocomplete="email" placeholder="you@company.com" aria-describedby="newsletter-feedback" required>' +
      '          <button class="btn btn-secondary" type="submit">Subscribe</button>' +
      '        </div>' +
      '        <p class="form-error" id="newsletter-feedback" role="status" aria-live="polite"></p>' +
      '      </form>' +
      '    </div>' +
      '    <div>' +
      '      <h2 class="footer-heading">Navigation</h2>' +
      '      <ul class="footer-links">' +
      pageLinks +
      '</ul>' +
      '    </div>' +
      '    <div>' +
      '      <h2 class="footer-heading">Capabilities</h2>' +
      '      <ul class="footer-links">' +
      serviceLinks +
      '</ul>' +
      '    </div>' +
      '    <div>' +
      '      <h2 class="footer-heading">Studio</h2>' +
      '      <ul class="footer-links">' +
      '        <li><a class="footer-link" href="mailto:hello@novastudio.design">hello@novastudio.design</a></li>' +
      '        <li><a class="footer-link" href="tel:+15125550194">+1 (512) 555-0194</a></li>' +
      '        <li><span class="footer-link">1104 East 6th St, Suite 210</span></li>' +
      '        <li><span class="footer-link">Austin, TX 78702</span></li>' +
      '      </ul>' +
      '    </div>' +
      '  </div>' +
      '  <div class="footer-bottom">' +
      '    <span>&copy; 2027 Nova Studio LLC. All rights reserved.</span>' +
      '    <span>Built with semantic HTML, OKLCH tokens, and WCAG 2.2 AA standards.</span>' +
      '  </div>' +
      '</div>';

    var form = document.getElementById('footer-newsletter');
    var input = document.getElementById('newsletter-email');
    var feedback = document.getElementById('newsletter-feedback');
    if (form && input && feedback) {
      form.addEventListener('submit', function (event) {
        event.preventDefault();
        var value = input.value.trim();
        var valid = /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(value);
        if (!valid) {
          input.setAttribute('aria-invalid', 'true');
          feedback.textContent = 'Enter a valid email address to subscribe.';
          feedback.style.color = 'var(--status-err)';
          input.focus();
          return;
        }
        input.removeAttribute('aria-invalid');
        feedback.textContent = 'Subscribed ' + value + ' to quarterly studio notes.';
        feedback.style.color = 'var(--status-ok)';
        form.reset();
        showToast('Subscribed to studio dispatch');
      });
    }
  }

  /* Reusable Project Card Renderer */
  function renderProjectCard(project, options) {
    var eager = options && options.eager;
    var loadingAttr = eager ? 'fetchpriority="high"' : 'loading="lazy"';
    return (
      '<article class="project-card reveal" data-category="' +
      escapeHtml(project.category) +
      '">' +
      '  <div class="media-frame">' +
      '    <img src="' +
      escapeHtml(project.image) +
      '" alt="' +
      escapeHtml(project.alt) +
      '" width="800" height="600" ' +
      loadingAttr +
      '>' +
      '  </div>' +
      '  <div class="project-card-body">' +
      '    <div class="project-card-meta">' +
      '      <span class="badge">' +
      escapeHtml(project.categoryLabel) +
      '</span>' +
      '      <span class="mono-label tabular">' +
      escapeHtml(project.client) +
      ' / ' +
      escapeHtml(project.year) +
      '</span>' +
      '    </div>' +
      '    <h3 class="project-card-title">' +
      escapeHtml(project.title) +
      '</h3>' +
      '    <p class="project-card-summary">' +
      escapeHtml(project.summary) +
      '</p>' +
      '    <div class="project-card-footer">' +
      '      <span class="project-metric">' +
      escapeHtml(project.metric) +
      '</span>' +
      '      <button type="button" class="btn btn-secondary btn-sm" data-project-open="' +
      escapeHtml(project.id) +
      '">Case study ' +
      ICONS.arrowUpRight +
      '</button>' +
      '    </div>' +
      '  </div>' +
      '</article>'
    );
  }

  /* Shared Case Study Modal Dialog */
  var lastTrigger = null;
  function initCaseStudyDialog() {
    if (!window.NOVA_DATA) return;
    var dialog = document.getElementById('case-study-dialog');
    if (!dialog) {
      dialog = document.createElement('dialog');
      dialog.id = 'case-study-dialog';
      dialog.className = 'case-dialog';
      dialog.setAttribute('aria-labelledby', 'case-dialog-title');
      document.body.appendChild(dialog);
    }

    function openCaseStudy(projectId, triggerEl) {
      var project = window.NOVA_DATA.projects.find(function (p) {
        return p.id === projectId;
      });
      if (!project) return;
      lastTrigger = triggerEl || document.activeElement;

      var outcomesHtml = project.outcomes
        .map(function (item) {
          return '<li>' + ICONS.check + '<span>' + escapeHtml(item) + '</span></li>';
        })
        .join('');

      var tagsHtml = project.deliverables
        .map(function (tag) {
          return '<span class="badge">' + escapeHtml(tag) + '</span>';
        })
        .join('');

      dialog.innerHTML =
        '<div class="dialog-head">' +
        '  <div>' +
        '    <span class="mono-label tabular">' +
        escapeHtml(project.client) +
        ' / ' +
        escapeHtml(project.year) +
        '</span>' +
        '    <h2 id="case-dialog-title">' +
        escapeHtml(project.title) +
        '</h2>' +
        '  </div>' +
        '  <button type="button" class="btn btn-icon" data-dialog-close aria-label="Close case study">' +
        ICONS.close +
        '</button>' +
        '</div>' +
        '<div class="dialog-body">' +
        '  <div class="media-frame dialog-media">' +
        '    <img src="' +
        escapeHtml(project.image) +
        '" alt="' +
        escapeHtml(project.alt) +
        '">' +
        '  </div>' +
        '  <div class="dialog-grid">' +
        '    <div>' +
        '      <p class="dialog-section-label">Challenge</p>' +
        '      <p>' +
        escapeHtml(project.challenge) +
        '</p>' +
        '    </div>' +
        '    <div>' +
        '      <p class="dialog-section-label">Approach</p>' +
        '      <p>' +
        escapeHtml(project.solution) +
        '</p>' +
        '    </div>' +
        '  </div>' +
        '  <div>' +
        '    <p class="dialog-section-label">Measured Outcomes</p>' +
        '    <ul class="service-deliverables">' +
        outcomesHtml +
        '</ul>' +
        '  </div>' +
        '  <div>' +
        '    <p class="dialog-section-label">Deliverables</p>' +
        '    <div class="dialog-tags">' +
        tagsHtml +
        '</div>' +
        '  </div>' +
        '</div>' +
        '<div class="dialog-foot">' +
        '  <span class="badge badge-accent">' +
        escapeHtml(project.categoryLabel) +
        '</span>' +
        '  <a class="btn btn-primary btn-sm" href="contact.html?service=' +
        encodeURIComponent(project.category) +
        '">Discuss a similar project ' +
        ICONS.arrowRight +
        '</a>' +
        '</div>';

      dialog.showModal();
      var closeBtn = dialog.querySelector('[data-dialog-close]');
      if (closeBtn) {
        closeBtn.addEventListener('click', function () {
          dialog.close();
        });
      }
    }

    document.addEventListener('click', function (event) {
      var btn = event.target.closest('[data-project-open]');
      if (btn) {
        openCaseStudy(btn.getAttribute('data-project-open'), btn);
      }
    });

    dialog.addEventListener('click', function (event) {
      if (event.target === dialog) {
        dialog.close();
      }
    });

    dialog.addEventListener('close', function () {
      if (lastTrigger && typeof lastTrigger.focus === 'function') {
        lastTrigger.focus();
      }
    });
  }

  /* Scroll Reveal Observer (respects prefers-reduced-motion) */
  function initRevealObserver() {
    var nodes = document.querySelectorAll('.reveal');
    if (!nodes.length) return;

    var reduced =
      window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (reduced || typeof IntersectionObserver === 'undefined') {
      nodes.forEach(function (el) {
        el.classList.add('is-visible');
      });
      return;
    }

    var observer = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            entry.target.classList.add('is-visible');
            observer.unobserve(entry.target);
          }
        });
      },
      { rootMargin: '0px 0px -40px 0px', threshold: 0.08 }
    );

    nodes.forEach(function (el) {
      observer.observe(el);
    });
  }

  /* Featured Projects Mount for Home Page */
  function mountFeaturedProjects() {
    var container = document.getElementById('featured-projects-grid');
    if (!container || !window.NOVA_DATA) return;
    var featured = window.NOVA_DATA.projects.filter(function (p) {
      return p.featured;
    });
    container.innerHTML = featured
      .map(function (project) {
        return renderProjectCard(project, { eager: false });
      })
      .join('');
  }

  /* Team Grid Mount for About Page */
  function mountTeamGrid() {
    var container = document.getElementById('team-grid');
    if (!container || !window.NOVA_DATA) return;
    container.innerHTML = window.NOVA_DATA.team
      .map(function (member, idx) {
        return (
          '<article class="team-card reveal" style="--reveal-delay:' +
          idx * 50 +
          'ms">' +
          '  <div class="media-frame team-portrait">' +
          '    <img src="' +
          escapeHtml(member.image) +
          '" alt="' +
          escapeHtml(member.alt) +
          '" width="600" height="750" loading="lazy">' +
          '  </div>' +
          '  <div class="team-info">' +
          '    <h3 class="team-name">' +
          escapeHtml(member.name) +
          '</h3>' +
          '    <p class="team-role">' +
          escapeHtml(member.role) +
          '</p>' +
          '    <p class="team-bio">' +
          escapeHtml(member.bio) +
          '</p>' +
          '  </div>' +
          '</article>'
        );
      })
      .join('');
  }

  window.NovaUI = {
    ICONS: ICONS,
    escapeHtml: escapeHtml,
    renderProjectCard: renderProjectCard,
    showToast: showToast,
    initRevealObserver: initRevealObserver
  };

  document.addEventListener('DOMContentLoaded', function () {
    mountHeader();
    mountFooter();
    mountFeaturedProjects();
    mountTeamGrid();
    initCaseStudyDialog();
    initRevealObserver();
  });
})();
