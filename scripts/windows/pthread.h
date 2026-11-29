/* A small <pthread.h> for the C examples on Windows (MSVC and clang-cl have
   none). Only what the examples use: pthread_create and pthread_join.
   scripts/win_common.ps1 puts this folder on the include path; Linux and
   macOS never see it. */
#ifndef RENDERFI_EXAMPLES_PTHREAD_H
#define RENDERFI_EXAMPLES_PTHREAD_H

#include <process.h>
#include <stdint.h>
#include <stdlib.h>

/* from <windows.h>, which is not included here: it defines many names */
__declspec(dllimport) unsigned long __stdcall WaitForSingleObject(void *handle, unsigned long milliseconds);
__declspec(dllimport) int __stdcall CloseHandle(void *handle);

typedef struct rf_pthread {
    uintptr_t handle;
    void *(*start)(void *);
    void *arg;
    void *result;
} rf_pthread;

typedef rf_pthread *pthread_t;

static unsigned __stdcall rf_pthread_main(void *p) {
    rf_pthread *t = (rf_pthread *)p;
    t->result = t->start(t->arg);
    return 0;
}

/* attr must be NULL */
static int pthread_create(pthread_t *thread, const void *attr, void *(*start)(void *), void *arg) {
    rf_pthread *t = (rf_pthread *)malloc(sizeof *t);
    (void)attr;
    if (!t) return 12; /* ENOMEM */
    t->start = start;
    t->arg = arg;
    t->result = NULL;
    t->handle = _beginthreadex(NULL, 0, rf_pthread_main, t, 0, NULL);
    if (!t->handle) {
        free(t);
        return 11; /* EAGAIN */
    }
    *thread = t;
    return 0;
}

static int pthread_join(pthread_t thread, void **result) {
    WaitForSingleObject((void *)thread->handle, 0xFFFFFFFFul); /* INFINITE */
    CloseHandle((void *)thread->handle);
    if (result) *result = thread->result;
    free(thread);
    return 0;
}

#endif
