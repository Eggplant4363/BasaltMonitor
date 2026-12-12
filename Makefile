CC      ?= gcc
PKG_CONFIG ?= pkg-config
CFLAGS  ?= -O2 -Wall -Wextra
CFLAGS  += $(shell $(PKG_CONFIG) --cflags gtk+-3.0)
LIBS    := $(shell $(PKG_CONFIG) --libs gtk+-3.0)
LDLIBS  := $(LIBS) -lm -pthread

PREFIX  ?= /usr/local
BINDIR  ?= $(PREFIX)/bin

all: basalt-hud

basalt-hud: basalt-hud.c
	$(CC) $(CFLAGS) -o $@ $< $(LDLIBS)

install: basalt-hud
	install -Dm755 basalt-hud $(DESTDIR)$(BINDIR)/basalt-hud

clean:
	rm -f basalt-hud

.PHONY: all install clean
