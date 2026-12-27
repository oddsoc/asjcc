/* Sets up the capabilities which a program needs before calling main, and what
 * happens if it goes outside one of them. */

#define UART 0x10000000
#define FINISHER 0x100000
#define DDC 0x03f
#define MSTATUS_FS 0x2000
#define PERM_WRITE (1 << 0)
#define PERM_EXECUTE (1 << 17)

/* What the program returns if there's an exception, plus what caused it. */
#define TRAPPED 64

    .section .text.start, "ax", @progbits
    .option norvc
    .globl _start
    .type _start, @function
_start:
    /* Everything is derived from this, which can access all of memory. */
    csrr    s0, DDC
    /* This is ymodeswy, which isn't in the base extension. */
    .insn r 0x7b, 0, 0x2b, x0, x0, x0

    lly     t0, trap
    csrw    mtvec, t0
    li      t0, MSTATUS_FS
    csrs    mstatus, t0

    /* s1 is for data, s2 for constants and s3 for functions. This clears the
     * permissions in t0. */
    li      t0, PERM_EXECUTE
    ypermc  s1, s0, t0
    li      t0, PERM_EXECUTE | PERM_WRITE
    ypermc  s2, s0, t0
    auipc   s3, 0
    li      t0, PERM_WRITE
    ypermc  s3, s3, t0

    /* Each of these is where to put a capability, what it's to, the offset, the
     * size and the kind. */
    lly     s4, __start___cap_relocs
    lly     s5, __stop___cap_relocs
.Lnext_reloc:
    bgeu    s4, s5, .Lrelocated
    ld      t0, 0(s4)
    ld      t1, 8(s4)
    ld      t2, 16(s4)
    ld      t3, 24(s4)
    ld      a0, 32(s4)
    addi    a1, s4, 40
    yaddrw  s4, s4, a1
    yaddrw  t0, s1, t0

    bltz    a0, .Lfunction
    ymv     a2, s1
    beqz    a0, .Ldata
    ymv     a2, s2
.Ldata:
    yaddrw  t1, a2, t1
    beqz    t3, .Lno_bounds
    ybndsw  t1, t1, t3
.Lno_bounds:
    yadd    t1, t1, t2
    sy      t1, 0(t0)
    j       .Lnext_reloc
.Lfunction:
    yaddrw  t1, s3, t1
    yadd    t1, t1, t2
    yseale  t1, t1
    sy      t1, 0(t0)
    j       .Lnext_reloc

.Lrelocated:
    lly     t0, __stack_start
    lly     t1, __stack_end
    sub     t2, t1, t0
    yaddrw  sp, s1, t0
    ybndsw  sp, sp, t2
    yadd    sp, sp, t2

    lly     t0, __tls_start
    lly     t1, __tls_end
    sub     t2, t1, t0
    yaddrw  tp, s1, t0
    ybndsrw tp, tp, t2

    /* The devices and the heap, which the library uses. */
    li      t0, UART
    yaddrw  t0, s1, t0
    ybndswi t0, t0, 1
    lgy     t1, uart
    sy      t0, 0(t1)
    lly     t0, __heap_start
    lly     t1, __heap_end
    sub     t2, t1, t0
    yaddrw  t0, s1, t0
    ybndsw  t0, t0, t2
    lgy     t1, heap
    sy      t0, 0(t1)
    li      t0, FINISHER
    yaddrw  t0, s1, t0
    csrw    mscratch, t0

    /* The program can't get any of these back. */
    ymv     s0, zero
    ymv     s1, zero
    ymv     s2, zero
    ymv     s3, zero
    ymv     t0, zero
    li      a0, 0
    li      a1, 0
    call    main

    .globl exit
    .type exit, @function
exit:
    andi    a0, a0, 0xff
.Lexit:
    csrr    t0, mscratch
    slli    a0, a0, 16
    li      t1, 0x3333
    or      a0, a0, t1
    sw      a0, 0(t0)
.Lwait:
    j       .Lwait

    .balign 4
trap:
    csrr    a0, mcause
    addi    a0, a0, TRAPPED
    j       .Lexit
    .size _start, . - _start

    /* void *set_bounds(void *ptr, unsigned long size) */
    .globl set_bounds
    .type set_bounds, @function
set_bounds:
    ybndsrw a0, a0, a1
    ret
    .size set_bounds, . - set_bounds

    /* How much can be accessed, and whether anything can be. */
    .globl length_of
    .type length_of, @function
length_of:
    ylenr   a0, a0
    ret
    .size length_of, . - length_of

    .globl base_of
    .type base_of, @function
base_of:
    ybaser  a0, a0
    ret
    .size base_of, . - base_of

    .globl has_tag
    .type has_tag, @function
has_tag:
    ytagr   a0, a0
    ret
    .size has_tag, . - has_tag
