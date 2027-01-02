/* Nova Studio — interaction layer */
(() => {
  "use strict";

  const root = document.documentElement;
  root.classList.remove("no-js");

  const $ = (sel, scope = document) => scope.querySelector(sel);
  const $$ = (sel, scope = document) => Array.from(scope.querySelectorAll(sel));
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const EMAIL = /^[^\s@]+@[^\s@]+\.[a-z]{2,}$/i;

  /* ---------- Mobile navigation ---------- */
  const initNav = () => {
    const nav = $(".site-nav");
    if (!nav) return;

    const toggle = $(".nav-toggle", nav);
    const drawer = $(".nav-drawer", nav);
    const desktop = window.matchMedia("(min-width: 861px)");

    const setOpen = (open) => {
      if (!toggle || !drawer) return;
      toggle.setAttribute("aria-expanded", String(open));
      drawer.dataset.open = String(open);
    };

    toggle?.addEventListener("click", () => {
      setOpen(toggle.getAttribute("aria-expanded") !== "true");
    });

    drawer?.addEventListener("click", (event) => {
      if (event.target instanceof Element && event.target.closest("a") && !desktop.matches) setOpen(false);
    });

    document.addEventListener("keydown", (event) => {
      if (event.key !== "Escape") return;
      if (toggle?.getAttribute("aria-expanded") !== "true") return;
      setOpen(false);
      toggle.focus();
    });

    document.addEventListener("click", (event) => {
      if (desktop.matches || toggle?.getAttribute("aria-expanded") !== "true") return;
      if (event.target instanceof Node && !nav.contains(event.target)) setOpen(false);
    });

    desktop.addEventListener("change", (event) => {
      if (event.matches) setOpen(false);
    });

    const onScroll = () => nav.classList.toggle("is-stuck", window.scrollY > 8);
    onScroll();
    window.addEventListener("scroll", onScroll, { passive: true });
  };

  /* ---------- Scroll reveal ---------- */
  const initReveal = () => {
    const items = $$("[data-reveal]");
    if (!items.length) return;

    if (reduceMotion || !("IntersectionObserver" in window)) {
      items.forEach((el) => el.classList.add("is-visible"));
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add("is-visible");
          observer.unobserve(entry.target);
        });
      },
      { rootMargin: "0px 0px -8% 0px", threshold: 0.12 }
    );

    items.forEach((el, i) => {
      const group = el.parentElement;
      const index = group ? Array.from(group.children).indexOf(el) : i;
      el.style.setProperty("--reveal-delay", `${Math.min(index, 6) * 70}ms`);
      observer.observe(el);
    });
  };

  /* ---------- Animated counters ---------- */
  const initCounters = () => {
    const counters = $$("[data-count-to]");
    if (!counters.length) return;

    const render = (el, value) => {
      const decimals = Number(el.dataset.countDecimals || 0);
      el.textContent = `${el.dataset.countPrefix || ""}${value.toFixed(decimals)}${
        el.dataset.countSuffix || ""
      }`;
    };

    const run = (el) => {
      const target = Number(el.dataset.countTo);
      if (!Number.isFinite(target)) return;
      if (reduceMotion) {
        render(el, target);
        return;
      }
      const duration = 1200;
      const start = performance.now();
      const tick = (now) => {
        const p = Math.min((now - start) / duration, 1);
        render(el, target * (1 - Math.pow(1 - p, 3)));
        if (p < 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    };

    if (!("IntersectionObserver" in window)) {
      counters.forEach(run);
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          run(entry.target);
          observer.unobserve(entry.target);
        });
      },
      { threshold: 0.6 }
    );

    counters.forEach((el) => observer.observe(el));
  };

  /* ---------- Portfolio filters ---------- */
  const initFilters = () => {
    const gallery = $("[data-gallery]");
    if (!gallery) return;

    const buttons = $$("[data-filter]");
    const items = $$("[data-category]", gallery);
    const status = $("[data-gallery-status]");
    const empty = $("[data-gallery-empty]");

    buttons.forEach((btn) => {
      const value = btn.dataset.filter;
      const count =
        value === "all" ? items.length : items.filter((i) => i.dataset.category === value).length;
      const slot = $(".filter__count", btn);
      if (slot) slot.textContent = String(count);
    });

    const apply = (value) => {
      let shown = 0;
      items.forEach((item) => {
        const match = value === "all" || item.dataset.category === value;
        item.hidden = !match;
        if (match) shown += 1;
      });

      buttons.forEach((btn) => btn.setAttribute("aria-pressed", String(btn.dataset.filter === value)));
      if (empty) empty.hidden = shown > 0;
      if (status) {
        const label = buttons.find((b) => b.dataset.filter === value)?.dataset.label || value;
        status.textContent = `${shown} ${shown === 1 ? "project" : "projects"} shown in ${label}.`;
      }

      const url = new URL(window.location.href);
      value === "all" ? url.searchParams.delete("filter") : url.searchParams.set("filter", value);
      window.history.replaceState({}, "", url);
    };

    buttons.forEach((btn) =>
      btn.addEventListener("click", () => apply(btn.dataset.filter || "all"))
    );

    const requested = new URL(window.location.href).searchParams.get("filter");
    apply(buttons.some((b) => b.dataset.filter === requested) ? requested : "all");
  };

  /* ---------- Form validation ---------- */
  const validators = {
    required: (value) => value.trim().length > 0,
    email: (value) => EMAIL.test(value.trim()),
    minlength: (value, n) => value.trim().length >= Number(n),
  };

  const fieldError = (field) => {
    const type = field.type;
    const value = "value" in field ? String(field.value) : "";

    if (type === "checkbox") {
      return field.required && !field.checked ? field.dataset.errorRequired || "Please confirm to continue." : "";
    }
    if (field.required && !validators.required(value)) {
      return field.dataset.errorRequired || "This field is required.";
    }
    if (!value.trim()) return "";
    if (type === "email" && !validators.email(value)) {
      return field.dataset.errorEmail || "Enter a valid email address, such as name@company.com.";
    }
    if (type === "tel" && !/^[0-9+().\s-]{7,20}$/.test(value.trim())) {
      return field.dataset.errorPattern || "Enter a valid phone number.";
    }
    if (field.minLength > 0 && !validators.minlength(value, field.minLength)) {
      return (
        field.dataset.errorMinlength ||
        `Please use at least ${field.minLength} characters (${value.trim().length} so far).`
      );
    }
    return "";
  };

  const showError = (field, message) => {
    const wrap = field.closest(".field");
    const slot = wrap ? $(".field__error", wrap) : null;
    field.setAttribute("aria-invalid", message ? "true" : "false");
    if (slot) slot.textContent = message;
  };

  const initForms = () => {
    $$("form[data-validate]").forEach((form) => {
      const status = $("[data-form-status]", form);
      const fields = $$("input, select, textarea", form).filter((f) => f.type !== "hidden");

      fields.forEach((field) => {
        field.addEventListener("blur", () => showError(field, fieldError(field)));
        field.addEventListener("input", () => {
          if (field.getAttribute("aria-invalid") === "true") showError(field, fieldError(field));
        });
      });

      form.addEventListener("submit", (event) => {
        event.preventDefault();
        let firstBad = null;

        fields.forEach((field) => {
          const message = fieldError(field);
          showError(field, message);
          if (message && !firstBad) firstBad = field;
        });

        if (firstBad) {
          if (status) {
            status.className = "form__status form__status--error";
            status.textContent = "Please fix the highlighted fields and send again.";
          }
          firstBad.focus();
          return;
        }

        const name = $("#name", form);
        if (status) {
          status.className = "form__status form__status--ok";
          status.textContent = `Thanks${
            name && name.value.trim() ? `, ${name.value.trim().split(" ")[0]}` : ""
          } — your brief is in. A strategist replies within one business day.`;
        }
        form.reset();
        fields.forEach((field) => showError(field, ""));
        status?.focus?.();
      });
    });
  };

  /* ---------- Footer subscribe ---------- */
  const initSubscribe = () => {
    $$("[data-subscribe]").forEach((form) => {
      const input = $("input[type='email']", form);
      const msg = $("[data-subscribe-msg]", form);
      if (!input || !msg) return;

      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const value = input.value.trim();
        const ok = EMAIL.test(value);
        msg.dataset.state = ok ? "ok" : "error";
        msg.textContent = ok
          ? "You are on the list. Look for Nova Notes on the first Tuesday."
          : "Enter a valid email address.";
        input.setAttribute("aria-invalid", String(!ok));
        if (ok) {
          form.reset();
          input.setAttribute("aria-invalid", "false");
        } else {
          input.focus();
        }
      });
    });
  };

  /* ---------- Footer year ---------- */
  const initYear = () => {
    $$("[data-year]").forEach((el) => {
      el.textContent = String(new Date().getFullYear());
    });
  };

  const start = () => {
    initNav();
    initReveal();
    initCounters();
    initFilters();
    initForms();
    initSubscribe();
    initYear();
  };

  document.readyState === "loading"
    ? document.addEventListener("DOMContentLoaded", start)
    : start();
})();
