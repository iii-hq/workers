package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"go.mau.fi/whatsmeow/types"
)

// What a native session received and the control plane has not taken yet
// (D-83). WhatsApp gives a message to a linked device once, so the worker
// keeps it on disk, one file each, until the control plane takes it: the
// messages are handed over in the order they came, also after a restart.
//
// The directory exists from the first time a control plane answers this
// worker. Without one nothing is kept and a message is offered once.

// arrivalsKeep is for how long a message nobody takes is offered.
const arrivalsKeep = 14 * 24 * time.Hour

// nativeArrival is one message a native session received.
type nativeArrival struct {
	Session  string        `json:"session"`
	Chat     types.JID     `json:"chat"`
	Sender   types.JID     `json:"sender"`
	FromMe   bool          `json:"from_me"`
	Text     string        `json:"text"`
	QuotedID string        `json:"quoted_id"`
	Report   nativeInbound `json:"report"`

	file string
	at   time.Time
	// answered: it was already read as an answer to an item.
	answered bool
}

type arrivals struct {
	dir string
	// take hands a message to the control plane; an error keeps it waiting.
	take func(ctx context.Context, arrival *nativeArrival) error
	// retry is the first wait after a failure; it doubles up to 30 s.
	retry time.Duration

	mu    sync.Mutex
	kept  bool
	last  int64
	queue []*nativeArrival
	more  chan struct{}
}

func newArrivals(dir string, take func(context.Context, *nativeArrival) error) *arrivals {
	a := &arrivals{dir: dir, take: take, retry: time.Second, more: make(chan struct{}, 1)}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return a
	}
	a.kept = true
	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		if strings.HasSuffix(entry.Name(), ".json") {
			names = append(names, entry.Name())
		}
	}
	sort.Strings(names)
	for _, name := range names {
		path := filepath.Join(dir, name)
		raw, err := os.ReadFile(path)
		arrival := &nativeArrival{file: path}
		var nanos int64
		if err == nil {
			err = json.Unmarshal(raw, arrival)
		}
		if err == nil {
			_, err = fmt.Sscanf(name, "%d.json", &nanos)
		}
		if err != nil {
			log.Print("WhatsApp message that was waiting could not be read")
			continue
		}
		arrival.at, a.last = time.Unix(0, nanos), nanos
		a.queue = append(a.queue, arrival)
	}
	return a
}

// begin: a control plane answered this worker, so from now on what it does not
// take is kept.
func (a *arrivals) begin() {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.kept {
		return
	}
	if err := privateInboxDirectory(a.dir); err != nil {
		log.Print("WhatsApp messages cannot be kept for the control plane; check the worker data directory permissions")
		return
	}
	a.kept = true
}

// linked reports whether a control plane ever answered this worker.
func (a *arrivals) linked() bool {
	if a == nil {
		return false
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.kept
}

func (a *arrivals) add(arrival *nativeArrival) error {
	a.mu.Lock()
	defer a.mu.Unlock()
	arrival.at = time.Now()
	if a.kept {
		a.last = max(a.last+1, arrival.at.UnixNano())
		raw, err := json.Marshal(arrival)
		if err != nil {
			return err
		}
		arrival.file = filepath.Join(a.dir, fmt.Sprintf("%020d.json", a.last))
		if err = writeArrival(arrival.file, raw); err != nil {
			return err
		}
	}
	a.queue = append(a.queue, arrival)
	select {
	case a.more <- struct{}{}:
	default:
	}
	return nil
}

func writeArrival(path string, raw []byte) error {
	f, err := os.OpenFile(path+".new", os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	if _, err = f.Write(raw); err == nil {
		err = f.Sync()
	}
	if closed := f.Close(); err == nil {
		err = closed
	}
	if err != nil {
		os.Remove(path + ".new")
		return err
	}
	return os.Rename(path+".new", path)
}

// run hands the messages over, one at a time, until ctx ends.
func (a *arrivals) run(ctx context.Context) {
	wait := a.retry
	for {
		a.mu.Lock()
		var next *nativeArrival
		if len(a.queue) > 0 {
			next = a.queue[0]
		}
		kept := a.kept
		a.mu.Unlock()
		if next == nil {
			select {
			case <-ctx.Done():
				return
			case <-a.more:
			}
			continue
		}
		takeCtx, cancel := context.WithTimeout(ctx, 45*time.Second)
		err := a.take(takeCtx, next)
		cancel()
		if ctx.Err() != nil {
			return
		}
		if err != nil && kept && time.Since(next.at) < arrivalsKeep {
			select {
			case <-ctx.Done():
				return
			case <-time.After(wait):
			}
			wait = min(wait*2, 30*time.Second)
			continue
		}
		wait = a.retry
		a.mu.Lock()
		a.queue = a.queue[1:]
		a.mu.Unlock()
		if next.file != "" {
			if err := os.Remove(next.file); err != nil && !errors.Is(err, os.ErrNotExist) {
				log.Print("WhatsApp message that was delivered could not be removed from the ones that wait")
			}
		}
	}
}

// takeArrival hands one message over: first as an answer to an item, then as a
// message to the person.
func (m *Manager) takeArrival(ctx context.Context, arrival *nativeArrival) error {
	if !arrival.answered {
		if err := m.attention.onNative(ctx, arrival.Session, arrival.Chat, arrival.Sender, arrival.Report.PushName, arrival.FromMe, arrival.Text, arrival.QuotedID); err != nil {
			return err
		}
		arrival.answered = true
	}
	return m.inbound.onNative(ctx, arrival.Report)
}

// controlPlaneAway: the call did not reach a control plane, so nothing was
// decided (iii_activity::channel::unreachable).
func controlPlaneAway(err error) bool {
	if err == nil {
		return false
	}
	var remote *iii.InvocationError
	if !errors.As(err, &remote) {
		return true
	}
	switch strings.ToLower(remote.Code) {
	case "function_not_found", "invocation_stopped", "timeout":
		return true
	}
	return false
}

// reportAgain: a report that failed this way is to be made again
// (iii_activity::channel::report_again). A control plane that has just started
// does not know its channels yet and answers forbidden.
func reportAgain(err error) bool {
	var remote *iii.InvocationError
	return err != nil && !(errors.As(err, &remote) && strings.ToLower(remote.Code) == "invalid_request")
}
