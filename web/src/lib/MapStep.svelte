<script lang="ts">
  // A map the model showed: a line that says what it shows, then the map with a pin for each
  // place and a card beside it (below it on a phone): the place's name, what it is, where, a
  // picture and a few lines from Wikipedia. Several places are numbered, and the card shows one
  // at a time: its arrows or a pin choose which. The map library loads only when a reply has a
  // map; the tiles come from OpenFreeMap, drawn in the app's theme. Inline, the map leaves the
  // wheel and one finger to the chat's scrolling (it says how to move it); full size, it takes
  // them.
  import type { Map as MapLibre, Marker, StyleSpecification } from 'maplibre-gl'
  import { untrack } from 'svelte'
  import type { MapStep } from './convs.svelte'
  import Icon from './Icon.svelte'
  import {
    baseStyle,
    coordinatesText,
    firstView,
    kindText,
    loadMapLibre,
    placesText,
    themedStyle,
  } from './map-style'
  import { settings } from './settings.svelte'
  import { storedPreview } from './stored-image'
  import { webUrl } from './util'

  let { step }: { step: MapStep } = $props()

  /** The room a map keeps around its places, in pixels: more above, where a pin stands over its
      place, and on the right, under the zoom buttons. */
  const ROOM = { top: 64, bottom: 28, left: 36, right: 56 }

  const places = $derived(step.places)
  const several = $derived(places.length > 1)
  /** the place the card shows, by its place in the list */
  let chosen = $state(0)
  const place = $derived(places[Math.min(chosen, places.length - 1)])
  /** the map fills the window */
  let big = $state(false)
  /** the map couldn't be drawn: the library didn't load, or there's no WebGL */
  let failed = $state(false)

  let frame = $state<HTMLDivElement>()
  let map: MapLibre | undefined
  /** OpenFreeMap's style, as it is, which the theme colours */
  let style: StyleSpecification | undefined
  let pins: Marker[] = []

  const asked = $derived(placesText(step.asked))
  const shows = $derived(several ? `${places.length} places` : (place?.name ?? asked))

  // the map is made again only when what it shows changes, not each time the reply's steps are
  // sent again while it's written
  const drawn = $derived(
    step.state === 'ok' && places.length ? JSON.stringify([places, step.zoom ?? null]) : '',
  )

  $effect(() => {
    if (!drawn || !frame) return
    const container = frame
    const shown: MapStep['places'] = JSON.parse(drawn)[0]
    const view = firstView(shown, step.zoom)
    let gone = false
    let made: MapLibre | undefined
    Promise.all([loadMapLibre(), baseStyle()])
      .then(([lib, base]) => {
        if (gone) return
        style = base
        made = new lib.Map({
          container,
          style: themedStyle(base, untrack(() => settings.theme)),
          ...('bounds' in view
            ? { bounds: view.bounds, fitBoundsOptions: { padding: ROOM, maxZoom: view.maxZoom } }
            : { center: view.center, zoom: view.zoom }),
          attributionControl: { compact: true },
          cooperativeGestures: !untrack(() => big),
          dragRotate: false,
          pitchWithRotate: false,
          touchPitch: false,
        })
        made.touchZoomRotate.disableRotation()
        const drawing = made
        pins = shown.map((p, i) =>
          new lib.Marker({ element: pin(i, p.name), anchor: 'bottom' }).setLngLat([p.lon, p.lat]).addTo(drawing),
        )
        map = drawing
        markChosen()
      })
      .catch(() => {
        if (!gone) failed = true
      })
    return () => {
      gone = true
      made?.remove()
      map = undefined
      pins = []
    }
  })

  // the theme as it changes: only the paint differs. A map still loading its first style would
  // drop the change, so it takes it once it has loaded.
  $effect(() => {
    const theme = settings.theme
    const drawing = map
    if (!drawing || !style) return
    const themed = themedStyle(style, theme)
    if (drawing.isStyleLoaded()) drawing.setStyle(themed)
    else drawing.once('style.load', () => drawing.setStyle(themedStyle(style!, settings.theme)))
  })

  // the map takes the wheel and one finger only full size; and it fits its frame as that changes
  $effect(() => {
    const full = big
    if (map) {
      if (full) map.cooperativeGestures.disable()
      else map.cooperativeGestures.enable()
    }
  })
  $effect(() => {
    if (!frame) return
    const watch = new ResizeObserver(() => map?.resize())
    watch.observe(frame)
    return () => watch.disconnect()
  })

  /** A pin: numbered when there are several places. A click shows its place in the card. The
      map library moves the button itself; the drop it shows is turned inside it. */
  function pin(i: number, name: string) {
    const button = document.createElement('button')
    button.type = 'button'
    button.className = several ? 'map-pin map-pin--n' : 'map-pin'
    button.title = name
    button.setAttribute('aria-label', `Show ${name}`)
    const drop = document.createElement('span')
    drop.className = 'map-pin__drop'
    button.append(drop)
    if (several) {
      const number = document.createElement('span')
      number.className = 'map-pin__n'
      number.textContent = String(i + 1)
      button.append(number)
    }
    button.addEventListener('click', (e) => {
      e.stopPropagation()
      choose(i)
    })
    return button
  }

  function markChosen() {
    pins.forEach((p, i) => p.getElement().classList.toggle('is-chosen', several && i === chosen))
  }

  /** Shows place `i` in the card, and on the map when it's out of sight. */
  function choose(i: number) {
    chosen = (i + places.length) % places.length
    markChosen()
    const p = places[chosen]
    if (map && p && !map.getBounds().contains([p.lon, p.lat])) map.easeTo({ center: [p.lon, p.lat] })
  }

  function onkeydowncapture(e: KeyboardEvent) {
    // before the page's own Escape, which would stop a reply
    if (big && e.key === 'Escape') {
      e.preventDefault()
      big = false
    }
  }
</script>

<svelte:window {onkeydowncapture} />

{#if big}
  <button class="backdrop" aria-label="Close the map" onclick={() => (big = false)}></button>
{/if}

<section class="mapstep is-{step.state}" class:big aria-label="Map">
  <div class="mapstep__line">
    <Icon name="map" size="sm" />
    <span>
      {#if step.state === 'run'}
        Finds <b>{asked}</b>
      {:else if step.state === 'err'}
        Couldn't find <b>{asked}</b>
      {:else if step.state === 'stopped'}
        Stopped finding <b>{asked}</b>
      {:else}
        Shows <b>{shows}</b> on a map
      {/if}
    </span>
    {#if step.state === 'run'}
      <span class="dots"><i></i><i></i><i></i></span>
    {:else if step.state === 'err'}
      <small class="why">{step.err}</small>
    {:else if step.state === 'stopped'}
      <small>stopped by you</small>
    {:else if step.missing.length}
      <small class="missing-count">{step.missing.length} not found</small>
    {/if}
    {#if step.state === 'ok'}
      <button
        class="btn-icon mapstep__size"
        title={big ? 'Close the full-size map' : 'Show the map full size'}
        aria-label={big ? 'Close the full-size map' : 'Show the map full size'}
        onclick={() => (big = !big)}><Icon name={big ? 'x' : 'expand'} size="sm" /></button
      >
    {/if}
  </div>

  {#if step.state === 'ok' && place}
    <div class="mapstep__body">
      <div class="mapstep__map">
        <div class="mapstep__frame" bind:this={frame}></div>
        {#if failed}
          <p class="mapstep__failed">The map couldn't be drawn here.</p>
        {:else}
          <div class="mapstep__zoom">
            <button class="zoombtn" title="Zoom in" aria-label="Zoom in" onclick={() => map?.zoomIn()}>+</button>
            <button class="zoombtn" title="Zoom out" aria-label="Zoom out" onclick={() => map?.zoomOut()}>−</button>
          </div>
        {/if}
      </div>

      <aside class="place-card" aria-live="polite">
        {#if place.picture}
          <img class="place-card__pic" use:storedPreview={place.picture} alt={place.name} />
        {/if}
        <div class="place-card__text">
          <div class="place-card__head">
            <b class="place-card__name">{place.name}</b>
            {#if place.kind}<span class="place-card__kind">{kindText(place.kind)}</span>{/if}
          </div>
          {#if place.in}<small class="place-card__in">{place.in}</small>{/if}
          {#if place.summary}<p class="place-card__summary">{place.summary}</p>{/if}
          {#if place.wikipedia || place.osm}
            <div class="place-card__links">
              {#if place.wikipedia}
                <a href={webUrl(place.wikipedia)} target="_blank" rel="noopener noreferrer">Wikipedia</a>
              {/if}
              {#if place.osm}
                <a href={webUrl(place.osm)} target="_blank" rel="noopener noreferrer">OpenStreetMap</a>
              {/if}
            </div>
          {/if}
          <small class="place-card__at">{coordinatesText(place.lat, place.lon)}</small>
        </div>
        {#if step.missing.length}
          <p class="place-card__missing">Not found: {placesText(step.missing)}</p>
        {/if}
        {#if several}
          <div class="place-card__nav">
            <button class="btn-icon" aria-label="The place before" onclick={() => choose(chosen - 1)}
              ><Icon name="chev-r" size="sm" /></button
            >
            <small>Place {chosen + 1} of {places.length}</small>
            <button class="btn-icon" aria-label="The next place" onclick={() => choose(chosen + 1)}
              ><Icon name="chev-r" size="sm" /></button
            >
          </div>
        {/if}
      </aside>
    </div>
  {/if}
</section>

<style>
  .mapstep {
    container-type: inline-size;
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
    overflow: hidden;
  }
  .mapstep.is-err {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line));
  }
  .mapstep__line {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 38px;
    padding: 4px 6px 4px 13px;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .mapstep__line > span:not(.dots) {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mapstep__line b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .mapstep__line small {
    font-size: 11.5px;
  }
  .why {
    color: var(--del);
    font-weight: 600;
  }
  .missing-count {
    color: var(--warn-text);
  }
  .mapstep__size {
    margin-left: auto;
    width: 28px;
    height: 28px;
  }

  .mapstep__body {
    display: flex;
    border-top: 1px solid var(--line-soft);
  }
  .mapstep__map {
    position: relative;
    flex: 1;
    min-width: 0;
    /* as tall as the card beside it, at least */
    min-height: 360px;
    background: var(--surface-2);
  }
  .mapstep__frame {
    position: absolute;
    inset: 0;
  }
  .mapstep__failed {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    margin: 0;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .mapstep__zoom {
    position: absolute;
    top: 10px;
    right: 10px;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--surface);
    box-shadow: var(--sh-bar);
    overflow: hidden;
  }
  .zoombtn {
    width: 30px;
    height: 30px;
    border: 0;
    background: none;
    color: var(--ink-soft);
    font: inherit;
    font-size: 17px;
    line-height: 1;
    cursor: pointer;
  }
  .zoombtn + .zoombtn {
    border-top: 1px solid var(--line-soft);
  }
  .zoombtn:hover {
    background: var(--surface-2);
    color: var(--ink);
  }

  .place-card {
    display: flex;
    flex-direction: column;
    flex: none;
    width: 308px;
    border-left: 1px solid var(--line-soft);
    font-size: 13px;
  }
  .place-card__pic {
    display: block;
    width: 100%;
    height: 140px;
    object-fit: cover;
    background: var(--surface-2);
  }
  .place-card__text {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 14px;
    min-width: 0;
  }
  .place-card__head {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 8px;
  }
  .place-card__name {
    color: var(--ink);
    font-size: 15px;
    font-weight: 700;
  }
  .place-card__kind {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--ink-muted);
    font-size: 11px;
    font-weight: 700;
  }
  .place-card__in,
  .place-card__at {
    color: var(--ink-muted);
    font-size: 12px;
  }
  .place-card__at {
    font-variant-numeric: tabular-nums;
  }
  .place-card__summary {
    margin: 0;
    color: var(--ink-soft);
    line-height: 1.45;
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .place-card__links {
    display: flex;
    gap: 12px;
    font-size: 12.5px;
  }
  .place-card__links a {
    color: var(--accent-text);
    text-decoration: none;
  }
  .place-card__links a:hover {
    text-decoration: underline;
  }
  .place-card__missing {
    margin: 0 14px 12px;
    padding: 6px 9px;
    border-radius: 8px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 12px;
  }
  .place-card__nav {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: auto;
    padding: 6px 8px;
    border-top: 1px solid var(--line-soft);
    color: var(--ink-muted);
  }
  .place-card__nav small {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .place-card__nav .btn-icon {
    width: 28px;
    height: 28px;
  }
  .place-card__nav .btn-icon:first-child :global(.ic) {
    transform: rotate(180deg);
  }

  /* a phone, or a narrow column: the card under the map, its picture a small square */
  @container (max-width: 620px) {
    .mapstep__body {
      flex-direction: column;
    }
    .mapstep__map {
      flex: none;
      min-height: 0;
      height: 230px;
    }
    .place-card {
      width: auto;
      border-left: 0;
      border-top: 1px solid var(--line-soft);
      display: grid;
      grid-template-columns: auto 1fr;
    }
    .place-card__pic {
      width: 72px;
      height: 72px;
      margin: 12px 0 12px 14px;
      border-radius: 8px;
    }
    .place-card__text {
      grid-column: 2;
    }
    .place-card__pic + .place-card__text {
      padding-left: 12px;
    }
    .place-card__text:first-child,
    .place-card__missing,
    .place-card__nav {
      grid-column: 1 / -1;
    }
  }

  /* full size: the map over the page, the card beside it */
  .mapstep.big {
    position: fixed;
    inset: 32px;
    z-index: 60;
    display: flex;
    flex-direction: column;
    box-shadow: var(--sh-pop);
  }
  .mapstep.big .mapstep__body {
    flex: 1;
    min-height: 0;
  }
  .mapstep.big .mapstep__map {
    height: auto;
    min-height: 0;
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 59;
    border: 0;
    background: rgba(0, 0, 0, 0.55);
    cursor: default;
  }
  @media (max-width: 700px) {
    .mapstep.big {
      inset: 0;
      border-radius: 0;
    }
  }

  /* the pins, which the map library places: a drop in the accent, ringed in the surface, its
     point on the place; numbered for several */
  :global(.map-pin) {
    --pin: 22px;
    position: relative;
    width: calc(var(--pin) + 6px);
    /* the drop's point, turned, is this far below its top */
    height: calc(var(--pin) * 1.21);
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }
  :global(.map-pin--n) {
    --pin: 26px;
  }
  :global(.map-pin__drop) {
    position: absolute;
    top: 0;
    left: 3px;
    width: var(--pin);
    height: var(--pin);
    box-sizing: border-box;
    border: 3px solid var(--surface);
    border-radius: 50% 50% 50% 0;
    transform: rotate(-45deg);
    background: var(--accent);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.35);
  }
  :global(.map-pin__n) {
    position: absolute;
    top: 0;
    left: 3px;
    display: grid;
    place-items: center;
    width: var(--pin);
    height: var(--pin);
    color: var(--accent-ink);
    font: 800 12px var(--font);
  }
  :global(.map-pin.is-chosen) {
    z-index: 1;
  }
  :global(.map-pin.is-chosen .map-pin__drop) {
    background: var(--ink);
  }
  :global(.map-pin.is-chosen .map-pin__n) {
    color: var(--bg);
  }
  /* the tiles' attribution, which their licence asks for, in the app's colours */
  .mapstep :global(.maplibregl-ctrl-attrib) {
    background: color-mix(in srgb, var(--surface) 85%, transparent);
    color: var(--ink-muted);
    font: 11px var(--font);
  }
  .mapstep :global(.maplibregl-ctrl-attrib a) {
    color: var(--ink-soft);
  }
  .mapstep :global(.maplibregl-ctrl-attrib-button) {
    background-color: var(--surface);
  }
  .mapstep :global(.maplibregl-cooperative-gesture-screen) {
    font: 14px var(--font);
  }
</style>
