(() => {
  "use strict";

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  const initNav = () => {
    const toggle = $("[data-nav-toggle]");
    const menu = $("[data-nav-menu]");
    if (!toggle || !menu) return;

    const setOpen = (open) => {
      toggle.setAttribute("aria-expanded", String(open));
      menu.classList.toggle("is-open", open);
      document.body.classList.toggle("is-locked", open && window.innerWidth <= 900);
    };

    toggle.addEventListener("click", () =>
      setOpen(toggle.getAttribute("aria-expanded") !== "true")
    );

    menu.addEventListener("click", (e) => {
      if (e.target.closest("a")) setOpen(false);
    });

    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && toggle.getAttribute("aria-expanded") === "true") {
        setOpen(false);
        toggle.focus();
      }
    });

    document.addEventListener("click", (e) => {
      if (
        toggle.getAttribute("aria-expanded") === "true" &&
        !e.target.closest("[data-nav-menu]") &&
        !e.target.closest("[data-nav-toggle]")
      )
        setOpen(false);
    });

    window.addEventListener("resize", () => {
      if (window.innerWidth > 900) setOpen(false);
    });
  };

  const initHeader = () => {
    const header = $("[data-header]");
    const toTop = $("[data-to-top]");
    if (!header && !toTop) return;

    const onScroll = () => {
      const y = window.scrollY;
      if (header) header.classList.toggle("is-stuck", y > 8);
      if (toTop) toTop.classList.toggle("is-visible", y > 600);
    };

    onScroll();
    window.addEventListener("scroll", onScroll, { passive: true });

    if (toTop)
      toTop.addEventListener("click", () =>
        window.scrollTo({ top: 0, behavior: reduced ? "auto" : "smooth" })
      );
  };

  const initReveal = () => {
    const items = $$(".reveal");
    if (!items.length) return;

    if (reduced || !("IntersectionObserver" in window)) {
      items.forEach((el) => el.classList.add("is-visible"));
      return;
    }

    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add("is-visible");
          io.unobserve(entry.target);
        });
      },
      { rootMargin: "0px 0px -8% 0px", threshold: 0.1 }
    );

    items.forEach((el, i) => {
      if (!el.style.getPropertyValue("--delay")) {
        const group = el.closest("[data-stagger]");
        if (group) {
          const index = Array.from(group.children).indexOf(el.closest("[data-stagger] > *"));
          el.style.setProperty("--delay", `${Math.max(index, 0) * 70}ms`);
        } else {
          el.style.setProperty("--delay", `${(i % 4) * 60}ms`);
        }
      }
      io.observe(el);
    });
  };

  const initCounters = () => {
    const counters = $$("[data-count]");
    if (!counters.length) return;

    const run = (el) => {
      const target = Number(el.dataset.count);
      const suffix = el.dataset.suffix || "";
      if (!Number.isFinite(target)) return;
      if (reduced) {
        el.textContent = `${target}${suffix}`;
        return;
      }
      const start = performance.now();
      const dur = 1100;
      const tick = (now) => {
        const p = Math.min((now - start) / dur, 1);
        const eased = 1 - Math.pow(1 - p, 3);
        el.textContent = `${Math.round(target * eased)}${suffix}`;
        if (p < 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    };

    if (!("IntersectionObserver" in window)) {
      counters.forEach(run);
      return;
    }

    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          run(entry.target);
          io.unobserve(entry.target);
        });
      },
      { threshold: 0.4 }
    );

    counters.forEach((el) => io.observe(el));
  };

  const initFilters = () => {
    const bar = $("[data-filters]");
    const grid = $("[data-work-grid]");
    if (!bar || !grid) return;

    const buttons = $$(".filter", bar);
    const items = $$(".work-item", grid);
    const status = $("[data-filter-status]");
    const empty = $("[data-empty]");

    const apply = (value) => {
      let shown = 0;
      items.forEach((item) => {
        const cats = (item.dataset.category || "").split(/\s+/);
        const match = value === "all" || cats.includes(value);
        item.classList.toggle("is-hidden", !match);
        item.toggleAttribute("inert", !match);
        if (match) shown += 1;
      });

      buttons.forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.filter === value)));
      if (empty) empty.hidden = shown > 0;
      if (status)
        status.textContent = `${shown} ${shown === 1 ? "project" : "projects"} shown${
          value === "all" ? "" : ` in ${value.replace(/-/g, " ")}`
        }.`;

      const url = new URL(window.location.href);
      value === "all" ? url.searchParams.delete("filter") : url.searchParams.set("filter", value);
      window.history.replaceState({}, "", url);
    };

    bar.addEventListener("click", (e) => {
      const btn = e.target.closest(".filter");
      if (btn) apply(btn.dataset.filter);
    });

    const initial = new URL(window.location.href).searchParams.get("filter");
    apply(initial && buttons.some((b) => b.dataset.filter === initial) ? initial : "all");
  };

  const initForm = () => {
    const form = $("[data-form]");
    if (!form) return;

    const statusBox = $("[data-form-status]");
    const emailRe = /^[^\s@]+@[^\s@]+\.[a-z]{2,}$/i;

    const rules = {
      name: (v) => (v.trim().length >= 2 ? "" : "Please enter your full name."),
      email: (v) => (emailRe.test(v.trim()) ? "" : "Please enter a valid email address."),
      company: () => "",
      phone: (v) =>
        !v.trim() || /^[+]?[\d\s().-]{7,20}$/.test(v.trim())
          ? ""
          : "Please enter a valid phone number, or leave it empty.",
      service: (v) => (v ? "" : "Please select a service."),
      budget: (v) => (v ? "" : "Please select a budget range."),
      message: (v) =>
        v.trim().length >= 20 ? "" : "Please tell us a little more (20 characters minimum).",
      consent: (v, el) => (el.checked ? "" : "Please accept the privacy policy to continue."),
    };

    const fieldOf = (el) => el.closest(".field");

    const setError = (el, msg) => {
      const field = fieldOf(el);
      if (!field) return;
      const box = $(".error", field);
      field.classList.toggle("is-invalid", Boolean(msg));
      el.setAttribute("aria-invalid", msg ? "true" : "false");
      if (box) box.textContent = msg;
    };

    const validate = (el) => {
      const rule = rules[el.name];
      if (!rule) return true;
      const msg = rule(el.value, el);
      setError(el, msg);
      return !msg;
    };

    const controls = $$("input, select, textarea", form).filter((el) => rules[el.name]);

    controls.forEach((el) => {
      el.addEventListener("blur", () => validate(el));
      el.addEventListener("input", () => {
        if (fieldOf(el)?.classList.contains("is-invalid")) validate(el);
      });
      el.addEventListener("change", () => validate(el));
    });

    const params = new URL(window.location.href).searchParams;
    const service = form.elements.service;
    const wanted = params.get("service");
    if (wanted && service && Array.from(service.options).some((o) => o.value === wanted))
      service.value = wanted;

    const packageMap = { launch: "under-10k", growth: "25-60k", partner: "retainer" };
    const chosen = packageMap[params.get("package")];
    if (chosen && form.elements.budget) form.elements.budget.value = chosen;

    const project = params.get("project");
    if (project && form.elements.message && !form.elements.message.value)
      form.elements.message.value = `I saw your ${project.replace(
        /-/g,
        " "
      )} project and would like something similar. Here is what we are working on: `;

    const showStatus = (type, text) => {
      if (!statusBox) return;
      statusBox.className = `form-status is-visible is-${type}`;
      statusBox.textContent = text;
    };

    form.addEventListener("submit", (e) => {
      e.preventDefault();

      if (form.querySelector('[name="website"]')?.value) return;

      const invalid = controls.filter((el) => !validate(el));

      if (invalid.length) {
        showStatus(
          "error",
          `Please fix ${invalid.length} ${invalid.length === 1 ? "field" : "fields"} and send again.`
        );
        invalid[0].focus();
        return;
      }

      const button = $('button[type="submit"]', form);
      const label = button ? button.textContent : "";
      if (button) {
        button.disabled = true;
        button.textContent = "Sending…";
      }

      window.setTimeout(() => {
        const name = form.elements.name.value.trim().split(" ")[0];
        showStatus(
          "success",
          `Thanks, ${name}. Your brief reached the studio — expect a reply within one business day.`
        );
        form.reset();
        controls.forEach((el) => setError(el, ""));
        if (button) {
          button.disabled = false;
          button.textContent = label;
        }
        statusBox?.focus();
      }, 700);
    });
  };

  const initYear = () => {
    $$("[data-year]").forEach((el) => {
      el.textContent = String(new Date().getFullYear());
    });
  };

  const init = () => {
    initNav();
    initHeader();
    initReveal();
    initCounters();
    initFilters();
    initForm();
    initYear();
  };

  document.readyState === "loading"
    ? document.addEventListener("DOMContentLoaded", init)
    : init();
})();
