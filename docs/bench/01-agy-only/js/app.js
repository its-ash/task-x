(function () {
  const DATA = window.NOVA_DATA;
  const UI = window.NOVA_UI;

  function initHomePage() {
    const primarySlot = document.getElementById('featured-primary');
    const secondarySlot = document.getElementById('featured-secondary');
    if (primarySlot && secondarySlot) {
      const featured = DATA.projects.filter((p) => p.featured);
      if (featured[0]) {
        primarySlot.appendChild(UI.createProjectCard(featured[0], { wide: true }));
      }
      featured.slice(1, 3).forEach((proj) => {
        secondarySlot.appendChild(UI.createProjectCard(proj, { wide: false }));
      });
    }

    const servicesSlot = document.getElementById('home-services-index');
    if (servicesSlot) {
      servicesSlot.innerHTML = DATA.services
        .map(
          (service) => `
          <li class="index-row">
            <span class="index-num">${service.index}</span>
            <div>
              <h3 class="index-title"><a href="services.html#${service.id}">${service.name}</a></h3>
              <p class="index-desc">${service.shortDesc}</p>
            </div>
            <span class="index-price">From ${service.projectPrice}</span>
          </li>
        `
        )
        .join('');
    }
  }

  function initAboutPage() {
    const teamGrid = document.getElementById('team-grid');
    if (!teamGrid) return;
    teamGrid.innerHTML = DATA.team
      .map(
        (member) => `
        <article class="team-card">
          <div class="media-frame team-photo">
            <img src="${member.image}" alt="${member.alt}" width="640" height="800" loading="lazy" decoding="async">
          </div>
          <div>
            <h3 class="team-name">${member.name}</h3>
            <p class="team-role">${member.role}</p>
          </div>
          <p class="team-bio">${member.bio}</p>
        </article>
      `
      )
      .join('');
  }

  function initServicesPage() {
    const grid = document.getElementById('services-grid');
    const billingBtns = document.querySelectorAll('[data-billing-mode]');
    const billingStatus = document.getElementById('billing-status');
    if (!grid) return;

    let currentMode = 'project';

    function renderServices(mode) {
      currentMode = mode;
      grid.innerHTML = DATA.services
        .map((service) => {
          const price = mode === 'retainer' ? service.retainerPrice : service.projectPrice;
          const cadence = mode === 'retainer' ? service.retainerCadence : service.projectCadence;
          const priceSuffix = mode === 'retainer' ? ' / mo' : '';
          return `
            <article class="service-card" id="${service.id}">
              <div class="service-card-head">
                <div class="service-card-top">
                  <span class="mono tabular" style="font-size:var(--text-xs);color:var(--accent-ink)">${service.index}</span>
                  <span class="badge">${service.tag}</span>
                </div>
                <h2 class="service-card-title">${service.name}</h2>
                <p class="service-card-desc">${service.description}</p>
              </div>
              <div class="service-price-box">
                <span class="service-price">${price}<span style="font-size:var(--text-sm);font-weight:var(--weight-regular);color:var(--ink-secondary)">${priceSuffix}</span></span>
                <span class="service-cadence">${cadence}</span>
              </div>
              <ul class="deliverables-list" aria-label="${service.name} deliverables">
                ${service.deliverables
                  .map(
                    (item) => `
                    <li class="deliverables-item">
                      <span class="deliverables-bullet" aria-hidden="true"></span>
                      <span>${item}</span>
                    </li>
                  `
                  )
                  .join('')}
              </ul>
              <div>
                <a class="btn btn-secondary btn-block" href="contact.html?service=${encodeURIComponent(service.name)}">
                  <span>Scope ${service.name.split(' ')[0].toLowerCase()} engagement</span>
                  ${UI.ICONS.arrowRight}
                </a>
              </div>
            </article>
          `;
        })
        .join('');

      if (billingStatus) {
        billingStatus.textContent =
          mode === 'retainer'
            ? 'Showing monthly partner retainer pricing.'
            : 'Showing fixed-scope project pricing.';
      }
    }

    billingBtns.forEach((btn) => {
      btn.addEventListener('click', () => {
        const mode = btn.dataset.billingMode;
        if (mode === currentMode) return;
        billingBtns.forEach((b) => b.setAttribute('aria-pressed', String(b === btn)));
        renderServices(mode);
      });
    });

    renderServices('project');
  }

  function initPortfolioPage() {
    const filterBar = document.getElementById('portfolio-filters');
    const grid = document.getElementById('portfolio-grid');
    const status = document.getElementById('portfolio-status');
    if (!filterBar || !grid) return;

    const params = new URLSearchParams(window.location.search);
    const initialCat = DATA.categories.some((c) => c.id === params.get('category'))
      ? params.get('category')
      : 'all';
    let activeCategory = initialCat;

    function countFor(catId) {
      if (catId === 'all') return DATA.projects.length;
      return DATA.projects.filter((p) => p.category === catId).length;
    }

    function renderFilters() {
      filterBar.innerHTML = DATA.categories
        .map((cat) => {
          const pressed = cat.id === activeCategory;
          return `
            <button
              type="button"
              class="segmented-btn"
              data-filter="${cat.id}"
              aria-pressed="${pressed}"
            >
              <span>${cat.label}</span>
              <span class="segmented-count">${countFor(cat.id)}</span>
            </button>
          `;
        })
        .join('');

      filterBar.querySelectorAll('[data-filter]').forEach((btn) => {
        btn.addEventListener('click', () => {
          activeCategory = btn.dataset.filter;
          filterBar.querySelectorAll('[data-filter]').forEach((b) => {
            b.setAttribute('aria-pressed', String(b === btn));
          });
          renderProjects();
        });
      });
    }

    function renderProjects() {
      const filtered =
        activeCategory === 'all'
          ? DATA.projects
          : DATA.projects.filter((p) => p.category === activeCategory);

      grid.innerHTML = '';

      if (!filtered.length) {
        const empty = document.createElement('div');
        empty.className = 'empty-state';
        empty.innerHTML = `
          <h2 style="font-size:var(--text-xl)">No projects in this category</h2>
          <p style="color:var(--ink-secondary)">Reset the filter to view all selected client engagements.</p>
          <button type="button" class="btn btn-secondary btn-sm" data-reset-filter>Show all work</button>
        `;
        empty.querySelector('[data-reset-filter]').addEventListener('click', () => {
          activeCategory = 'all';
          renderFilters();
          renderProjects();
        });
        grid.appendChild(empty);
      } else {
        filtered.forEach((project, idx) => {
          const isWide = activeCategory === 'all' && project.wide;
          grid.appendChild(UI.createProjectCard(project, { wide: isWide, eager: idx === 0 }));
        });
      }

      if (status) {
        const catObj = DATA.categories.find((c) => c.id === activeCategory);
        const label = catObj ? catObj.label : 'All Work';
        status.textContent = `Showing ${filtered.length} ${filtered.length === 1 ? 'project' : 'projects'} in ${label}`;
      }
    }

    renderFilters();
    renderProjects();

    const projectParam = params.get('project');
    if (projectParam) {
      window.NOVA_OPEN_PROJECT(projectParam);
    }
  }

  function initContactPage() {
    const form = document.getElementById('contact-form');
    if (!form) return;

    const serviceSelect = document.getElementById('contact-service');
    const messageField = document.getElementById('contact-message');
    const charCount = document.getElementById('message-char-count');
    const alertBox = document.getElementById('form-error-summary');
    const successBox = document.getElementById('form-success');
    const resetBtn = document.getElementById('form-reset-btn');
    const summaryName = document.getElementById('success-client-name');
    const summaryService = document.getElementById('success-service-name');

    const params = new URLSearchParams(window.location.search);
    const presetService = params.get('service');
    if (presetService && serviceSelect) {
      const match = Array.from(serviceSelect.options).find(
        (opt) => opt.value.toLowerCase() === presetService.toLowerCase() || opt.textContent.toLowerCase().includes(presetService.toLowerCase())
      );
      if (match) serviceSelect.value = match.value;
    }

    if (messageField && charCount) {
      const updateCount = () => {
        charCount.textContent = `${messageField.value.length} / 1000 characters`;
      };
      messageField.addEventListener('input', updateCount);
      updateCount();
    }

    const validators = {
      name(val) {
        const trimmed = val.trim();
        if (!trimmed) return 'Enter your full name so we know who to reply to.';
        if (trimmed.length < 2) return 'Name must be at least 2 characters.';
        return '';
      },
      email(val) {
        const trimmed = val.trim();
        if (!trimmed) return 'Enter a work email address.';
        const emailRegex = /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/;
        if (!emailRegex.test(trimmed)) return 'Enter a valid email address such as alex@company.com.';
        return '';
      },
      service(val) {
        if (!val) return 'Select the primary service you want to discuss.';
        return '';
      },
      message(val) {
        const trimmed = val.trim();
        if (!trimmed) return 'Share a short overview of your project goals and timeline.';
        if (trimmed.length < 20) return 'Add at least 20 characters so our partners can prepare a useful reply.';
        if (trimmed.length > 1000) return 'Keep your brief under 1000 characters.';
        return '';
      }
    };

    function validateField(input) {
      const rule = validators[input.name];
      if (!rule) return true;
      const errorMsg = rule(input.value);
      const errSlot = document.getElementById(`error-${input.name}`);
      if (errSlot) errSlot.textContent = errorMsg;
      input.setAttribute('aria-invalid', errorMsg ? 'true' : 'false');
      return !errorMsg;
    }

    ['name', 'email', 'service', 'message'].forEach((fieldName) => {
      const el = form.elements[fieldName];
      if (!el) return;
      el.addEventListener('blur', () => validateField(el));
      el.addEventListener('input', () => {
        if (el.getAttribute('aria-invalid') === 'true') {
          validateField(el);
        }
      });
    });

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const fields = ['name', 'email', 'service', 'message']
        .map((n) => form.elements[n])
        .filter(Boolean);

      let firstInvalid = null;
      let errorCount = 0;

      fields.forEach((field) => {
        const ok = validateField(field);
        if (!ok) {
          errorCount += 1;
          if (!firstInvalid) firstInvalid = field;
        }
      });

      if (firstInvalid) {
        if (alertBox) {
          alertBox.textContent = `Please review ${errorCount} highlighted ${errorCount === 1 ? 'field' : 'fields'} below before sending.`;
          alertBox.hidden = false;
        }
        firstInvalid.focus();
        return;
      }

      if (alertBox) alertBox.hidden = true;
      if (summaryName) summaryName.textContent = form.elements.name.value.trim();
      if (summaryService) summaryService.textContent = form.elements.service.value;

      form.hidden = true;
      if (successBox) {
        successBox.hidden = false;
        successBox.setAttribute('tabindex', '-1');
        successBox.focus();
      }
    });

    if (resetBtn) {
      resetBtn.addEventListener('click', () => {
        form.reset();
        ['name', 'email', 'service', 'message'].forEach((fieldName) => {
          const el = form.elements[fieldName];
          const errSlot = document.getElementById(`error-${fieldName}`);
          if (el) el.removeAttribute('aria-invalid');
          if (errSlot) errSlot.textContent = '';
        });
        if (charCount) charCount.textContent = '0 / 1000 characters';
        if (alertBox) alertBox.hidden = true;
        if (successBox) successBox.hidden = true;
        form.hidden = false;
        form.elements.name.focus();
      });
    }
  }

  document.addEventListener('DOMContentLoaded', () => {
    UI.mountHeader();
    UI.mountFooter();
    UI.createCaseStudyDialog();

    document.addEventListener('click', (event) => {
      const trigger = event.target.closest('[data-open-project]');
      if (!trigger) return;
      window.NOVA_OPEN_PROJECT(trigger.dataset.openProject, trigger);
    });

    const page = document.body.dataset.page;
    if (page === 'home') initHomePage();
    if (page === 'about') initAboutPage();
    if (page === 'services') initServicesPage();
    if (page === 'portfolio') initPortfolioPage();
    if (page === 'contact') initContactPage();

    UI.initRevealObserver();
  });
})();
