import mermaid, { type MermaidConfig } from 'mermaid';
import { useEffect, useId, useRef, useState } from 'react';

interface KadenaMermaidProps {
  code: string;
}

function getMermaidConfig(isDark: boolean): MermaidConfig {
  if (isDark) {
    return {
      securityLevel: 'loose',
      startOnLoad: false,
      theme: 'base',
      look: 'neo',
      fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
      flowchart: {
        curve: 'basis',
        nodeSpacing: 36,
        rankSpacing: 46,
        padding: 20,
        wrappingWidth: 260,
        htmlLabels: true,
        useMaxWidth: false,
      },
      sequence: {
        mirrorActors: false,
        actorMargin: 32,
        width: 155,
        height: 46,
        messageMargin: 34,
        boxMargin: 10,
        noteMargin: 12,
        diagramMarginX: 16,
        diagramMarginY: 16,
        useMaxWidth: true,
      },
      themeVariables: {
        darkMode: true,
        background: 'transparent',
        fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
        fontSize: '13px',
        primaryColor: '#0b241d',
        primaryTextColor: '#ecf4f1',
        primaryBorderColor: '#34d399',
        secondaryColor: '#0b2030',
        secondaryTextColor: '#e0f2fe',
        secondaryBorderColor: '#38bdf8',
        tertiaryColor: '#241a0b',
        tertiaryTextColor: '#fef3c7',
        tertiaryBorderColor: '#f59e0b',
        lineColor: '#5f7872',
        textColor: '#ecf4f1',
        mainBkg: '#0b241d',
        nodeBorder: '#34d399',
        clusterBkg: 'rgba(52, 211, 153, 0.04)',
        clusterBorder: 'rgba(52, 211, 153, 0.28)',
        defaultLinkColor: '#5f7872',
        titleColor: '#ecf4f1',
        edgeLabelBackground: '#0a1014',
        actorBkg: '#0f1c20',
        actorBorder: '#34d399',
        actorTextColor: '#ecf4f1',
        actorLineColor: 'rgba(52, 211, 153, 0.35)',
        signalColor: '#9ab3ac',
        signalTextColor: '#ecf4f1',
        labelBoxBkgColor: '#0f1b20',
        labelBoxBorderColor: 'rgba(56, 189, 248, 0.36)',
        labelTextColor: '#ecf4f1',
        noteBkgColor: 'rgba(52, 211, 153, 0.11)',
        noteBorderColor: 'rgba(52, 211, 153, 0.42)',
        noteTextColor: '#d1fae5',
        sequenceNumberColor: '#070b0e',
      },
    };
  }

  return {
    securityLevel: 'loose',
    startOnLoad: false,
    theme: 'base',
    look: 'neo',
    fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
    flowchart: {
      curve: 'basis',
      nodeSpacing: 36,
      rankSpacing: 46,
      padding: 20,
      wrappingWidth: 260,
      htmlLabels: true,
      useMaxWidth: false,
    },
    sequence: {
      mirrorActors: false,
      actorMargin: 32,
      width: 155,
      height: 46,
      messageMargin: 34,
      boxMargin: 10,
      noteMargin: 12,
      diagramMarginX: 16,
      diagramMarginY: 16,
      useMaxWidth: true,
    },
    themeVariables: {
      darkMode: false,
      background: 'transparent',
      fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
      fontSize: '13px',
      primaryColor: '#ecfdf5',
      primaryTextColor: '#064e3b',
      primaryBorderColor: '#059669',
      secondaryColor: '#f0f9ff',
      secondaryTextColor: '#0c4a6e',
      secondaryBorderColor: '#0284c7',
      tertiaryColor: '#fffbeb',
      tertiaryTextColor: '#78350f',
      tertiaryBorderColor: '#d97706',
      lineColor: '#5f756f',
      textColor: '#0b1614',
      mainBkg: '#ffffff',
      nodeBorder: '#059669',
      clusterBkg: '#f4faf7',
      clusterBorder: '#b7d4c8',
      defaultLinkColor: '#5f756f',
      titleColor: '#0b1614',
      edgeLabelBackground: '#ffffff',
      actorBkg: '#ffffff',
      actorBorder: '#059669',
      actorTextColor: '#0b1614',
      actorLineColor: '#b7d4c8',
      signalColor: '#3d524c',
      signalTextColor: '#0b1614',
      labelBoxBkgColor: '#ecfdf5',
      labelBoxBorderColor: '#a7f3d0',
      labelTextColor: '#064e3b',
      noteBkgColor: '#ecfdf5',
      noteBorderColor: '#34d399',
      noteTextColor: '#065f46',
      sequenceNumberColor: '#ffffff',
    },
  };
}

export default function KadenaMermaid({ code }: KadenaMermaidProps) {
  const id = `kda-diag-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`;
  const [svg, setSvg] = useState('');
  const [zoom, setZoom] = useState(1);
  const [renderError, setRenderError] = useState(false);
  const lastKey = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    const render = async () => {
      const rootClass = document.documentElement.classList;
      const isDark =
        rootClass.contains('dark') || rootClass.contains('rp-dark');
      const key = `${isDark ? 'dark' : 'light'}:${code}`;
      if (lastKey.current === key) return;
      lastKey.current = key;

      try {
        mermaid.initialize(getMermaidConfig(isDark));
        const { svg: rendered } = await mermaid.render(
          `${id}-${isDark ? 'd' : 'l'}`,
          code,
        );
        if (!cancelled) {
          setSvg(rendered);
          setRenderError(false);
        }
      } catch {
        lastKey.current = null;
        if (!cancelled) setRenderError(true);
      }
    };

    void render();
    const observer = new MutationObserver(() => {
      void render();
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['class'],
    });

    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [code, id]);

  if (renderError) return null;

  const zoomOut = () => setZoom((z) => Math.max(0.7, +(z - 0.15).toFixed(2)));
  const zoomIn = () => setZoom((z) => Math.min(1.6, +(z + 0.15).toFixed(2)));
  const zoomReset = () => setZoom(1);

  return (
    <div className="kda-diagram-card">
      <div className="kda-diagram-toolbar">
        <span className="kda-diagram-badge">DIAGRAM</span>
        <div
          className="kda-diagram-controls"
          role="group"
          aria-label="Diagram zoom"
        >
          <button
            type="button"
            className="kda-diagram-btn"
            onClick={zoomOut}
            aria-label="Zoom out diagram"
          >
            −
          </button>
          <button
            type="button"
            className="kda-diagram-btn kda-diagram-btn-pct"
            onClick={zoomReset}
            aria-label="Reset diagram zoom"
          >
            {Math.round(zoom * 100)}%
          </button>
          <button
            type="button"
            className="kda-diagram-btn"
            onClick={zoomIn}
            aria-label="Zoom in diagram"
          >
            +
          </button>
        </div>
      </div>
      <div className="kda-diagram-canvas">
        <div
          className="kda-diagram-svg"
          style={
            zoom !== 1
              ? { transform: `scale(${zoom})`, transformOrigin: 'top center' }
              : undefined
          }
          dangerouslySetInnerHTML={{ __html: svg }}
        />
      </div>
    </div>
  );
}
